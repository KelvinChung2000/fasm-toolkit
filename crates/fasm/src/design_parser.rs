use crate::design::{
    Constant, Design, FileId, Header, Instance, InstanceStatement, Item, LineStatement, Net,
    NetStatement, NetStatementKind, Pin, PipName, Span, Version,
};
use crate::error::{ParseError, ValidationError};
use crate::parser::{expected, identifier, is_word, parse_line, syntax_error};
use crate::source::is_program;
use std::ops::Range;
use winnow::ascii::{digit1, line_ending, space0, space1};
use winnow::combinator::{alt, cut_err, delimited, eof, not, opt, preceded, repeat, terminated};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{one_of, take_till, take_while};

struct SourceLine<'s> {
    text: &'s str,
    start: usize,
    number: usize,
}

struct Source<'s> {
    length: usize,
    rest: &'s str,
    number: usize,
}

impl<'s> Source<'s> {
    fn next(&mut self) -> Option<SourceLine<'s>> {
        if self.rest.is_empty() {
            return None;
        }
        let length = self
            .rest
            .find('\n')
            .map_or(self.rest.len(), |index| index + 1);
        let (text, rest) = self.rest.split_at(length);
        let start = self.length - self.rest.len();
        self.rest = rest;
        self.number += 1;
        Some(SourceLine {
            text,
            start,
            number: self.number,
        })
    }

    fn next_or(&mut self, expected: &str) -> Result<SourceLine<'s>, ParseError> {
        self.next().ok_or_else(|| ParseError::Syntax {
            line: self.number + 1,
            column: 1,
            found: "end of input".to_owned(),
            expected: expected.to_owned(),
        })
    }

    fn next_filled_or(&mut self, expected: &str) -> Result<SourceLine<'s>, ParseError> {
        loop {
            let line = self.next_or(expected)?;
            if !line.is_blank() {
                return Ok(line);
            }
        }
    }
}

impl<'s> SourceLine<'s> {
    fn content(&self) -> &'s str {
        self.text.trim_start_matches([' ', '\t'])
    }

    fn opens(&self, keyword: &str, next: impl Fn(char) -> bool) -> bool {
        let Some(after) = self.content().strip_prefix(keyword) else {
            return false;
        };
        let spaced = after.trim_start_matches([' ', '\t']);
        spaced.len() < after.len() && spaced.starts_with(next)
    }

    fn is_blank(&self) -> bool {
        matches!(self.content(), "" | "\n" | "\r\n" | "\r")
    }

    fn is_comment(&self) -> bool {
        self.content().starts_with('#')
    }

    fn closes(&self) -> bool {
        self.content().starts_with('}')
    }

    fn statement<T>(
        &self,
        mut body: impl FnMut(&mut &'s str) -> ModalResult<T>,
    ) -> Result<Statement<T>, ParseError> {
        let mut rest = self.text;
        let offset = |rest: &str| self.text.len() - rest.len();
        let fail = |rest: &str, error| syntax_error(self.text, rest, self.number, error);
        spaces(&mut rest).map_err(|error| fail(rest, error))?;
        let start = offset(rest);
        let value = body(&mut rest).map_err(|error| fail(rest, error))?;
        let end = self.text[..offset(rest)].trim_end().len();
        let comment = end_of_statement
            .parse_next(&mut rest)
            .map_err(|error| fail(rest, error))?;
        Ok(Statement {
            value,
            comment: comment.map(str::to_owned),
            span: self.span(self.start + start..self.start + end),
        })
    }

    /// The FASM on the line, or `None` when it is blank.
    fn fasm(&self) -> Result<Option<LineStatement>, ParseError> {
        let line = parse_line(&mut { self.text }, self.number)?;
        if line.is_blank() {
            return Ok(None);
        }
        let start = self.start + self.text.len() - self.content().len();
        let span = self.span(start..start + self.content().trim_end().len());
        Ok(Some(LineStatement {
            line,
            span: Some(span),
        }))
    }

    fn span(&self, bytes: Range<usize>) -> Span {
        let offset = |bytes| u32::try_from(bytes).expect("the text has at most `u32::MAX` bytes");
        Span {
            line: offset(self.number),
            bytes: Some(offset(bytes.start)..offset(bytes.end)),
            file: FileId::MAIN,
            via: None,
        }
    }
}

struct Statement<T> {
    value: T,
    comment: Option<String>,
    span: Span,
}

fn through_closing(opening: Span, closing: Span) -> Span {
    Span {
        bytes: (opening.bytes.zip(closing.bytes))
            .map(|(opening, closing)| opening.start..closing.end),
        ..opening
    }
}

fn spaces(input: &mut &str) -> ModalResult<()> {
    space0.void().parse_next(input)
}

fn comment<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    preceded('#', take_till(0.., ['\n', '\r'])).parse_next(input)
}

fn end_of_line(input: &mut &str) -> ModalResult<()> {
    alt((line_ending.void(), (opt('\r'), eof).void())).parse_next(input)
}

fn end_of_statement<'s>(input: &mut &'s str) -> ModalResult<Option<&'s str>> {
    delimited(
        space0,
        opt(comment),
        end_of_line.context(expected("the end of the line")),
    )
    .parse_next(input)
}

fn unescape(escaped: &str) -> String {
    let mut characters = escaped.chars();
    std::iter::from_fn(|| match characters.next() {
        Some('\\') => characters.next(),
        character => character,
    })
    .collect()
}

pub(crate) fn string(input: &mut &str) -> ModalResult<String> {
    let part = alt((
        take_while(1.., |c| !matches!(c, '"' | '\\' | '\n')),
        "\\\"",
        "\\\\",
    ));
    delimited(
        '"'.context(expected("a quoted name")),
        repeat::<_, _, (), _, _>(0.., part).take(),
        '"'.context(expected("`\"`, `\\\"` or `\\\\`")),
    )
    .map(unescape)
    .parse_next(input)
}

fn name(input: &mut &str) -> ModalResult<String> {
    identifier
        .context(expected("a name"))
        .map(str::to_owned)
        .parse_next(input)
}

/// Whether FASM++ can write `text` as the name of a tile, wire, pin or site type.
pub fn is_name(text: &str) -> bool {
    identifier.parse(text).is_ok()
}

/// Whether FASM++ can write `text` as the name of a site, which can have dots.
pub fn is_site_name(text: &str) -> bool {
    site_name.parse(text).is_ok()
}

fn site_name(input: &mut &str) -> ModalResult<String> {
    let segment = cut_err(identifier.context(expected("a name after `.`")));
    (
        identifier.context(expected("a site name")),
        repeat::<_, _, (), _, _>(0.., ('.', segment)),
    )
        .take()
        .map(str::to_owned)
        .parse_next(input)
}

fn keyword<'s>(word: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
    word.context(expected(word))
}

fn reserved<'s>(word: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
    terminated(word, not(one_of(is_word))).context(expected(word))
}

fn pin(input: &mut &str) -> ModalResult<Pin> {
    let (instance, name) = (string, preceded(space0, name)).parse_next(input)?;
    Ok(Pin { instance, name })
}

fn outpin(input: &mut &str) -> ModalResult<NetStatementKind> {
    preceded((reserved("outpin"), space0), pin)
        .map(NetStatementKind::Outpin)
        .parse_next(input)
}

fn inpin(input: &mut &str) -> ModalResult<NetStatementKind> {
    preceded((reserved("inpin"), space0), pin)
        .map(NetStatementKind::Inpin)
        .parse_next(input)
}

fn pip(input: &mut &str) -> ModalResult<NetStatementKind> {
    let (tile, source, _, destination) = preceded(
        (reserved("pip"), space0),
        (
            name,
            preceded(space0, name),
            delimited(space0, keyword("->"), space0),
            name,
        ),
    )
    .parse_next(input)?;
    Ok(NetStatementKind::Pip(PipName {
        tile,
        source,
        destination,
    }))
}

fn version<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    preceded(("fasmpp", space1), digit1.context(expected("a version"))).parse_next(input)
}

fn design_statement(input: &mut &str) -> ModalResult<(String, String)> {
    preceded(
        (keyword("design"), space1),
        (string, preceded((space0, keyword("part"), space0), string)),
    )
    .parse_next(input)
}

fn instance_line(input: &mut &str) -> ModalResult<(String, String, String)> {
    let (name, site_type, _, site, _) = preceded(
        ("inst", space1),
        (
            string,
            preceded(space0, name),
            delimited(space0, keyword("at"), space0),
            site_name,
            preceded(space0, keyword("{")),
        ),
    )
    .parse_next(input)?;
    Ok((name, site_type, site))
}

fn constant(input: &mut &str) -> ModalResult<Constant> {
    alt(("gnd".value(Constant::Gnd), "vcc".value(Constant::Vcc))).parse_next(input)
}

fn net_statement(input: &mut &str) -> ModalResult<(String, Option<Constant>)> {
    let head = (string, preceded(space0, opt(constant)));
    delimited(("net", space1), head, (space0, keyword("{"))).parse_next(input)
}

fn close(input: &mut &str) -> ModalResult<()> {
    keyword("}").void().parse_next(input)
}

fn parse_header(source: &mut Source<'_>, first: &SourceLine<'_>) -> Result<Header, ParseError> {
    let first_line = first.statement(version)?;
    let digits = first_line.value;
    let line = source.next_filled_or("`design`")?;
    let design_line = line.statement(design_statement)?;
    let (name, part) = design_line.value;
    if digits.trim_start_matches('0') != "1" {
        return Err(ParseError::Invalid {
            line: first.number,
            error: ValidationError::UnsupportedVersion {
                version: digits.to_owned(),
            },
        });
    }
    Ok(Header {
        version: Version::V1,
        name,
        part,
        version_comment: first_line.comment,
        design_comment: design_line.comment,
        span: Some(design_line.span),
    })
}

fn parse_instance(
    source: &mut Source<'_>,
    opening: &SourceLine<'_>,
) -> Result<Instance, ParseError> {
    let opened = opening.statement(instance_line)?;
    let (name, kind, site) = opened.value;
    let mut statements = Vec::new();
    loop {
        let line = source.next_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
            return Ok(Instance {
                name,
                kind,
                site,
                comment: opened.comment,
                statements,
                closing_comment: closed.comment,
                span: Some(through_closing(opened.span, closed.span)),
            });
        }
        statements.extend(line.fasm()?.map(InstanceStatement::Line));
    }
}

fn net_statement_of(statement: Statement<NetStatementKind>) -> NetStatement {
    NetStatement {
        kind: Some(statement.value),
        comment: statement.comment,
        span: Some(statement.span),
    }
}

fn parse_net(source: &mut Source<'_>, opening: &SourceLine<'_>) -> Result<Net, ParseError> {
    let opened = opening.statement(net_statement)?;
    let (name, constant) = opened.value;
    let mut statements = Vec::new();
    if constant.is_none() {
        let line = source.next_filled_or("`outpin`")?;
        statements.push(net_statement_of(line.statement(outpin)?));
    }
    loop {
        let line = source.next_filled_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
            return Ok(Net {
                name,
                constant,
                comment: opened.comment,
                statements,
                closing_comment: closed.comment,
                span: Some(through_closing(opened.span, closed.span)),
            });
        }
        statements.push(if line.is_comment() {
            let remark = line.statement(comment)?;
            NetStatement {
                kind: None,
                comment: Some(remark.value.to_owned()),
                span: Some(remark.span),
            }
        } else if line.content().starts_with("inpin") {
            net_statement_of(line.statement(inpin)?)
        } else {
            net_statement_of(line.statement(pip)?)
        });
    }
}

/// Parses FASM++ text of version 1, or plain FASM, which has no header. Leaves out blank lines
/// and returns the first fault in the text. Version 2 is a fault, because it needs a device.
pub fn parse_design(text: &str) -> Result<Design, ParseError> {
    if is_program(text) {
        return Err(ParseError::Invalid {
            line: 1,
            error: ValidationError::NeedsDevice,
        });
    }
    if u32::try_from(text.len()).is_err() {
        return Err(ParseError::Invalid {
            line: 1,
            error: ValidationError::TextTooLong { bytes: text.len() },
        });
    }
    let mut source = Source {
        length: text.len(),
        rest: text,
        number: 0,
    };
    let mut design = Design::default();
    while let Some(line) = source.next() {
        if line.number == 1 && line.opens("fasmpp", |c| c.is_ascii_digit()) {
            design.header = Some(parse_header(&mut source, &line)?);
        } else if line.opens("inst", |c| c == '"') {
            let instance = parse_instance(&mut source, &line)?;
            design.items.push(Item::Instance(instance));
        } else if line.opens("net", |c| c == '"') {
            design.items.push(Item::Net(parse_net(&mut source, &line)?));
        } else {
            design.items.extend(line.fasm()?.map(Item::Line));
        }
    }
    Ok(design)
}
