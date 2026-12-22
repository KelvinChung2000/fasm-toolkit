use crate::design::{
    Constant, Design, Driver, Header, Instance, Item, Net, Pin, Pip, PipName, Span, VERSION,
};
use crate::error::{ParseError, ValidationError};
use crate::parser::{expected, identifier, is_word, parse_line, syntax_error};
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

    fn is_remark(&self) -> bool {
        self.is_blank() || self.content().starts_with('#')
    }

    fn closes(&self) -> bool {
        self.content().starts_with('}')
    }

    fn statement<T>(
        &self,
        mut body: impl FnMut(&mut &'s str) -> ModalResult<T>,
    ) -> Result<(T, Place), ParseError> {
        let mut rest = self.text;
        let offset = |rest: &str| self.text.len() - rest.len();
        let fail = |rest: &str, error| syntax_error(self.text, rest, self.number, error);
        spaces(&mut rest).map_err(|error| fail(rest, error))?;
        let start = offset(rest);
        let value = body(&mut rest).map_err(|error| fail(rest, error))?;
        let end = offset(rest);
        end_of_statement
            .parse_next(&mut rest)
            .map_err(|error| fail(rest, error))?;
        let place = Place {
            line: self.number,
            bytes: self.start + start..self.start + end,
        };
        Ok((value, place))
    }
}

struct Place {
    line: usize,
    bytes: Range<usize>,
}

impl Place {
    fn through(self, closing: Place) -> Span {
        Span {
            line: self.line,
            bytes: Some(self.bytes.start..closing.bytes.end),
        }
    }
}

impl From<Place> for Span {
    fn from(place: Place) -> Self {
        Span {
            line: place.line,
            bytes: Some(place.bytes),
        }
    }
}

fn spaces(input: &mut &str) -> ModalResult<()> {
    space0.void().parse_next(input)
}

fn nothing(_: &mut &str) -> ModalResult<()> {
    Ok(())
}

fn end_of_statement(input: &mut &str) -> ModalResult<()> {
    (
        space0,
        opt(('#', take_till(0.., ['\n', '\r']))),
        alt((line_ending.void(), (opt('\r'), eof).void())).context(expected("the end of the line")),
    )
        .void()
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

fn string(input: &mut &str) -> ModalResult<String> {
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

fn pin(word: &'static str) -> impl FnMut(&mut &str) -> ModalResult<(String, String)> {
    move |input| {
        preceded((reserved(word), space0), (string, preceded(space0, name))).parse_next(input)
    }
}

fn pip(input: &mut &str) -> ModalResult<PipName> {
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
    Ok(PipName {
        tile,
        source,
        destination,
    })
}

fn version<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    preceded(("fasmpp", space1), digit1.context(expected("a version"))).parse_next(input)
}

fn design_statement(input: &mut &str) -> ModalResult<Header> {
    let (name, part) = preceded(
        (keyword("design"), space1),
        (string, preceded((space0, keyword("part"), space0), string)),
    )
    .parse_next(input)?;
    Ok(Header { name, part })
}

fn instance_statement(input: &mut &str) -> ModalResult<(String, String, String)> {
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

fn net_statement(input: &mut &str) -> ModalResult<(String, Option<Constant>)> {
    let (name, constant, _) = preceded(
        ("net", space1),
        (
            string,
            preceded(
                space0,
                opt(alt((
                    "gnd".value(Constant::Gnd),
                    "vcc".value(Constant::Vcc),
                ))),
            ),
            preceded(space0, keyword("{")),
        ),
    )
    .parse_next(input)?;
    Ok((name, constant))
}

fn close(input: &mut &str) -> ModalResult<()> {
    keyword("}").void().parse_next(input)
}

fn parse_header(source: &mut Source<'_>, first: &SourceLine<'_>) -> Result<Header, ParseError> {
    let (digits, _) = first.statement(version)?;
    let line = loop {
        let line = source.next_or("`design`")?;
        if !line.is_blank() {
            break line;
        }
    };
    let (header, _) = line.statement(design_statement)?;
    if digits.trim_start_matches('0') != VERSION.to_string() {
        return Err(ParseError::Invalid {
            line: first.number,
            error: ValidationError::UnsupportedVersion {
                version: digits.to_owned(),
            },
        });
    }
    Ok(header)
}

fn parse_instance(
    source: &mut Source<'_>,
    opening: &SourceLine<'_>,
) -> Result<Instance, ParseError> {
    let ((name, site_type, site), span) = opening.statement(instance_statement)?;
    let mut lines = Vec::new();
    loop {
        let line = source.next_or("`}`")?;
        if line.closes() {
            let (_, closing) = line.statement(close)?;
            return Ok(Instance {
                name,
                site_type,
                site,
                lines,
                span: Some(span.through(closing)),
            });
        }
        let parsed = parse_line(&mut { line.text }, line.number)?;
        if !parsed.is_blank() {
            lines.push(parsed);
        }
    }
}

fn to_pin((instance, name): (String, String), place: Place) -> Pin {
    Pin {
        instance,
        name,
        span: Some(place.into()),
    }
}

fn parse_net(source: &mut Source<'_>, opening: &SourceLine<'_>) -> Result<Net, ParseError> {
    let ((name, constant), span) = opening.statement(net_statement)?;
    let driver = match constant {
        Some(constant) => Driver::Constant(constant),
        None => {
            let line = loop {
                let line = source.next_or("`outpin`")?;
                if !line.is_blank() {
                    break line;
                }
            };
            let (outpin, span) = line.statement(pin("outpin"))?;
            Driver::Pin(to_pin(outpin, span))
        }
    };
    let (mut sinks, mut pips) = (Vec::new(), Vec::new());
    loop {
        let line = source.next_or("`}`")?;
        if line.is_remark() {
            line.statement(nothing)?;
            continue;
        }
        if line.closes() {
            let (_, closing) = line.statement(close)?;
            return Ok(Net {
                name,
                driver,
                sinks,
                pips,
                span: Some(span.through(closing)),
            });
        }
        if line.content().starts_with("inpin") {
            let (sink, span) = line.statement(pin("inpin"))?;
            sinks.push(to_pin(sink, span));
        } else {
            let (name, span) = line.statement(pip)?;
            pips.push(Pip {
                name,
                span: Some(span.into()),
            });
        }
    }
}

/// Parses FASM++ text, or plain FASM, which is FASM++ without a header. Leaves out
/// blank lines and returns the first fault in the text.
pub fn parse_design(text: &str) -> Result<Design, ParseError> {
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
            design
                .items
                .push(Item::Instance(parse_instance(&mut source, &line)?));
        } else if line.opens("net", |c| c == '"') {
            design.items.push(Item::Net(parse_net(&mut source, &line)?));
        } else {
            let parsed = parse_line(&mut { line.text }, line.number)?;
            if !parsed.is_blank() {
                design.items.push(Item::Line(parsed));
            }
        }
    }
    Ok(design)
}
