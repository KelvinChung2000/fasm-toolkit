use crate::design::{
    Chain, Comment, Constant, Design, Expression, FileId, Header, Import, Instance,
    InstanceStatement, Item, LineStatement, Lut, Macro, MacroItem, Net, NetStatement,
    NetStatementKind, Number, Pin, PipName, Place, Reserve, Setting, SettingValue, Span, Version,
};
use crate::error::{ParseError, ValidationError};
use crate::grammar::{self, NetLine};
use crate::model::Annotation;
use crate::parser::{
    ValueText, annotations, expected, identifier, is_word, number, parse_line, syntax_error,
    unexpected, value,
};
use std::ops::Range;
use winnow::ascii::{digit1, line_ending, space0, space1};
use winnow::combinator::{
    alt, cut_err, delimited, eof, fail, not, opt, peek, preceded, repeat, terminated,
};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{one_of, take_till, take_while};

const MOST_LEVELS: usize = 256;

struct SourceLine<'s> {
    text: &'s str,
    /// The text of the file from this line on.
    tail: &'s str,
    start: usize,
    number: usize,
    file: FileId,
}

struct Source<'s> {
    length: usize,
    rest: &'s str,
    number: usize,
    file: FileId,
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
        let tail = self.rest;
        let (text, rest) = tail.split_at(length);
        let start = self.length - self.rest.len();
        self.rest = rest;
        self.number += 1;
        Some(SourceLine {
            text,
            tail,
            start,
            number: self.number,
            file: self.file,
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

impl<'s> Source<'s> {
    /// The statement of version 2 that starts on `line`. It can go on over the lines after it.
    fn statement<T>(
        &mut self,
        line: &SourceLine<'s>,
        body: impl FnMut(&mut &'s str) -> ModalResult<T>,
    ) -> Result<Statement<T>, ParseError> {
        let (statement, rest) = line.statement_in(line.tail, body)?;
        if rest.len() < self.rest.len() {
            let more = &self.rest[..self.rest.len() - rest.len()];
            self.number += more.matches('\n').count();
            self.rest = rest;
        }
        Ok(statement)
    }
}

impl<'s> SourceLine<'s> {
    fn content(&self) -> &'s str {
        self.text.trim_start_matches([' ', '\t'])
    }

    fn opens(&self, keyword: &str, next: impl Fn(char) -> bool) -> bool {
        opens(self.content(), keyword, next)
    }

    fn states(&self, keyword: &str) -> bool {
        states(self.content(), keyword)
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
        body: impl FnMut(&mut &'s str) -> ModalResult<T>,
    ) -> Result<Statement<T>, ParseError> {
        let (statement, _) = self.statement_in(self.text, body)?;
        Ok(statement)
    }

    /// The statement at the start of `text`, and what is after its line.
    fn statement_in<T>(
        &self,
        text: &'s str,
        mut body: impl FnMut(&mut &'s str) -> ModalResult<T>,
    ) -> Result<(Statement<T>, &'s str), ParseError> {
        let mut rest = text;
        let offset = |rest: &str| text.len() - rest.len();
        let fail = |rest: &str, error| {
            let read = &text[..offset(rest)];
            let start = read.rfind('\n').map_or(0, |end| end + 1);
            let number = self.number + read.matches('\n').count();
            syntax_error(&text[start..], rest, number, error)
        };
        spaces(&mut rest).map_err(|error| fail(rest, error))?;
        let start = offset(rest);
        let value = body(&mut rest).map_err(|error| fail(rest, error))?;
        let end = text[..offset(rest)].trim_end().len();
        let comment = end_of_statement
            .parse_next(&mut rest)
            .map_err(|error| fail(rest, error))?;
        let statement = Statement {
            value,
            comment: comment.map(str::to_owned),
            span: self.span(self.start + start..self.start + end),
        };
        Ok((statement, rest))
    }

    /// The place of the text between two ends, each given as the rest of the file from there.
    fn span_between(&self, [start, end]: [&str; 2]) -> Span {
        let offset = |rest: &str| self.start + self.tail.len() - rest.len();
        self.span(offset(start)..offset(end))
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
            file: self.file,
            via: None,
        }
    }

    fn comment(&self) -> Result<Comment, ParseError> {
        let remark = self.statement(comment)?;
        Ok(Comment {
            text: remark.value.to_owned(),
            span: Some(remark.span),
        })
    }
}

fn opens(content: &str, keyword: &str, next: impl Fn(char) -> bool) -> bool {
    let Some(after) = content.strip_prefix(keyword) else {
        return false;
    };
    let spaced = after.trim_start_matches([' ', '\t']);
    spaced.len() < after.len() && spaced.starts_with(next)
}

/// Whether a line with `content` is a `keyword` statement and not a feature called `keyword`.
pub(crate) fn states(content: &str, keyword: &str) -> bool {
    opens(content, keyword, |c| {
        !matches!(c, '=' | '[' | '{' | '#' | '\r' | '\n')
    })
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

pub(crate) fn spaces(input: &mut &str) -> ModalResult<()> {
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

pub(crate) fn name(input: &mut &str) -> ModalResult<String> {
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

pub(crate) fn dotted_name(
    description: &'static str,
) -> impl FnMut(&mut &str) -> ModalResult<String> {
    move |input| {
        let segment = cut_err(identifier.context(expected("a name after `.`")));
        (
            identifier.context(expected(description)),
            repeat::<_, _, (), _, _>(0.., ('.', segment)),
        )
            .take()
            .map(str::to_owned)
            .parse_next(input)
    }
}

pub(crate) fn site_name(input: &mut &str) -> ModalResult<String> {
    dotted_name("a site name").parse_next(input)
}

fn keyword<'s>(word: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
    word.context(expected(word))
}

pub(crate) fn reserved<'s>(word: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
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

enum SettingText<'s> {
    Option(String),
    Number(ValueText<'s>),
}

impl SettingText<'_> {
    fn validate(self) -> Result<SettingValue, ValidationError> {
        let text = match self {
            Self::Option(option) => return Ok(SettingValue::Option(option)),
            Self::Number(text) => text,
        };
        let width = text.declared.map(|digits| number(digits, u64::BITS));
        Number::new(text.value(), width.transpose()?).map(SettingValue::Number)
    }
}

fn setting_value<'s>(input: &mut &'s str) -> ModalResult<SettingText<'s>> {
    let number = |input: &mut &'s str| {
        preceded(
            peek(one_of(|c: char| c.is_ascii_digit() || c == '\'')),
            cut_err(value),
        )
        .parse_next(input)
    };
    alt((
        preceded(peek('"'), cut_err(string)).map(SettingText::Option),
        identifier.map(|option| SettingText::Option(option.to_owned())),
        number.map(SettingText::Number),
        fail.context(expected("an option, a quoted option or a number")),
    ))
    .parse_next(input)
}

pub(crate) fn setting_name(input: &mut &str) -> ModalResult<String> {
    dotted_name("a setting name").parse_next(input)
}

fn setting<'s>(input: &mut &'s str) -> ModalResult<(String, SettingText<'s>)> {
    let value = preceded((space0, keyword(":"), space0), setting_value);
    (setting_name, value).parse_next(input)
}

/// An operator that waits for its right operand. A later one binds tighter.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Operator {
    Open,
    Or,
    Xor,
    And,
    Not,
}

/// Applies the last operators in `waiting` that bind as tight as `loosest`.
fn apply(waiting: &mut Vec<Operator>, values: &mut Vec<Expression>, loosest: Operator) {
    while let Some(operator) = waiting.pop_if(|operator| *operator >= loosest) {
        let mut operand = || Box::new(values.pop().expect("an operator has its operands"));
        let right = operand();
        let value = match operator {
            Operator::Open => unreachable!("only `)` takes `(` away"),
            Operator::Not => Expression::Not(right),
            Operator::And => Expression::And(operand(), right),
            Operator::Xor => Expression::Xor(operand(), right),
            Operator::Or => Expression::Or(operand(), right),
        };
        values.push(value);
    }
}

fn prefix(input: &mut &str) -> ModalResult<Operator> {
    alt(('~'.value(Operator::Not), '('.value(Operator::Open))).parse_next(input)
}

fn infix(input: &mut &str) -> ModalResult<Operator> {
    alt((
        '&'.value(Operator::And),
        '^'.value(Operator::Xor),
        '|'.value(Operator::Or),
    ))
    .parse_next(input)
}

fn atom(input: &mut &str) -> ModalResult<Expression> {
    cut_err(alt((
        grammar::constant.map(|constant| Expression::Constant(constant == Constant::Vcc)),
        identifier.map(|input| Expression::Input(input.to_owned())),
        fail.context(expected("a LUT input, `1'b0`, `1'b1`, `~` or `(`")),
    )))
    .parse_next(input)
}

/// Keeps its own stack, so the text cannot exhaust the one of the thread.
fn function(input: &mut &str) -> ModalResult<Expression> {
    let mut values = Vec::new();
    let mut waiting = Vec::new();
    loop {
        let levels = waiting
            .iter()
            .filter(|&&operator| matches!(operator, Operator::Not | Operator::Open));
        if levels.count() == MOST_LEVELS {
            cut_err(not(prefix))
                .context(expected("at most 256 levels of `~` and `(`"))
                .parse_next(input)?;
        }
        if let Some(operator) = opt(terminated(prefix, space0)).parse_next(input)? {
            waiting.push(operator);
            continue;
        }
        values.push(atom.parse_next(input)?);
        let operator = loop {
            if let Some(operator) = opt(delimited(space0, infix, space0)).parse_next(input)? {
                break operator;
            }
            apply(&mut waiting, &mut values, Operator::Or);
            if waiting.pop().is_none() {
                return Ok(values.pop().expect("a function has a value"));
            }
            cut_err((space0, ')'.context(expected("an operator or `)`")))).parse_next(input)?;
        };
        apply(&mut waiting, &mut values, operator);
        waiting.push(operator);
    }
}

fn lut(input: &mut &str) -> ModalResult<(String, String, Expression)> {
    let dot = '.'.context(expected("`.` and an output, as in `LUT.OUTPUT = FUNCTION`"));
    (
        name,
        preceded(dot, name),
        preceded((space0, keyword("="), space0), function),
    )
        .parse_next(input)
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

pub(crate) fn v1_instance_line(input: &mut &str) -> ModalResult<(String, String, String)> {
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

pub(crate) fn v1_constant(input: &mut &str) -> ModalResult<Constant> {
    alt(("gnd".value(Constant::Gnd), "vcc".value(Constant::Vcc))).parse_next(input)
}

fn net_statement(input: &mut &str) -> ModalResult<(String, Option<Constant>)> {
    let head = (string, preceded(space0, opt(v1_constant)));
    delimited(("net", space1), head, (space0, keyword("{"))).parse_next(input)
}

fn close(input: &mut &str) -> ModalResult<()> {
    keyword("}").void().parse_next(input)
}

fn parse_header(source: &mut Source<'_>, first: &SourceLine<'_>) -> Result<Header, ParseError> {
    let first_line = first.statement(version)?;
    let digits = first_line.value;
    let version = match digits.trim_start_matches('0') {
        "1" => Some(Version::V1),
        "2" => Some(Version::V2),
        _ => None,
    };
    let line = source.next_filled_or("`design`")?;
    let design_line = match version {
        Some(Version::V2) => line.statement(grammar::design_line)?,
        Some(Version::V1) | None => line.statement(design_statement)?,
    };
    let (name, part) = design_line.value;
    let version = version.ok_or_else(|| ParseError::Invalid {
        line: first.number,
        error: ValidationError::UnsupportedVersion {
            version: digits.to_owned(),
        },
    })?;
    Ok(Header {
        version,
        name,
        part,
        version_comment: first_line.comment,
        design_comment: design_line.comment,
        span: Some(design_line.span),
    })
}

/// `statement` and the annotations after it.
fn annotated<'s, T>(
    statement: impl FnMut(&mut &'s str) -> ModalResult<T>,
) -> impl FnMut(&mut &'s str) -> ModalResult<(T, Vec<Annotation>)> {
    let annotations = opt(preceded(space0, annotations)).map(Option::unwrap_or_default);
    let mut parser = (statement, annotations);
    move |input| parser.parse_next(input)
}

fn parse_setting(line: &SourceLine<'_>) -> Result<Setting, ParseError> {
    let statement = line.statement(annotated(setting))?;
    let ((name, text), annotations) = statement.value;
    let value = text.validate().map_err(|error| ParseError::Invalid {
        line: line.number,
        error,
    })?;
    Ok(Setting {
        name,
        value,
        annotations,
        comment: statement.comment,
        span: Some(statement.span),
    })
}

fn parse_lut(line: &SourceLine<'_>) -> Result<Lut, ParseError> {
    let statement = line.statement(annotated(lut))?;
    let ((name, output, function), annotations) = statement.value;
    Ok(Lut {
        name,
        output,
        function,
        annotations,
        comment: statement.comment,
        span: Some(statement.span),
    })
}

/// What a line of an instance states.
pub(crate) enum InstanceLineKind {
    Setting,
    Equation,
    Fasm,
}

/// Decides by the first character after the name on a line with `content`.
pub(crate) fn instance_line_kind(content: &str) -> InstanceLineKind {
    let after = content.trim_start_matches(|c| is_word(c) || c == '.');
    match after.trim_start_matches([' ', '\t']).chars().next() {
        Some(':') => InstanceLineKind::Setting,
        Some('=') => InstanceLineKind::Equation,
        _ => InstanceLineKind::Fasm,
    }
}

fn parse_instance_statement(
    line: &SourceLine<'_>,
) -> Result<Option<InstanceStatement>, ParseError> {
    Ok(match instance_line_kind(line.content()) {
        InstanceLineKind::Setting => Some(InstanceStatement::Setting(parse_setting(line)?)),
        InstanceLineKind::Equation => Some(InstanceStatement::Lut(parse_lut(line)?)),
        InstanceLineKind::Fasm => line.fasm()?.map(InstanceStatement::Line),
    })
}

/// Adds the statements up to the `}` to `instance`, whose span is that of its first line.
fn parse_body(
    source: &mut Source<'_>,
    instance: Instance,
    opening: Span,
    statement: fn(&SourceLine<'_>) -> Result<Option<InstanceStatement>, ParseError>,
) -> Result<Instance, ParseError> {
    let mut statements = Vec::new();
    loop {
        let line = source.next_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
            return Ok(Instance {
                statements,
                closing_comment: closed.comment,
                span: Some(through_closing(opening, closed.span)),
                ..instance
            });
        }
        statements.extend(statement(&line)?);
    }
}

fn parse_instance(
    source: &mut Source<'_>,
    opening: &SourceLine<'_>,
) -> Result<Instance, ParseError> {
    let opened = opening.statement(v1_instance_line)?;
    let (name, kind, site) = opened.value;
    let instance = Instance {
        name,
        kind,
        place: Place::Site(site),
        comment: opened.comment,
        statements: Vec::new(),
        closing_comment: None,
        span: None,
    };
    parse_body(source, instance, opened.span, |line| {
        Ok(line.fasm()?.map(InstanceStatement::Line))
    })
}

fn parse_new_instance<'s>(
    source: &mut Source<'s>,
    opening: &SourceLine<'s>,
) -> Result<Instance, ParseError> {
    let opened = source.statement(opening, grammar::instance_line)?;
    let instance = Instance {
        name: opened.value.name,
        kind: opened.value.kind,
        place: opened.value.place,
        comment: opened.comment,
        statements: Vec::new(),
        closing_comment: None,
        span: None,
    };
    if !opened.value.is_open {
        return Ok(Instance {
            span: Some(opened.span),
            ..instance
        });
    }
    parse_body(source, instance, opened.span, parse_instance_statement)
}

fn net_statement_of(statement: Statement<NetStatementKind>) -> NetStatement {
    NetStatement {
        kind: Some(statement.value),
        comment: statement.comment,
        span: Some(statement.span),
    }
}

/// Adds the statements up to the `}` to `net`, whose span is that of its first line.
fn parse_statements<'s>(
    source: &mut Source<'s>,
    net: Net,
    opening: Span,
    mut statement: impl FnMut(
        &mut Source<'s>,
        &SourceLine<'s>,
    ) -> Result<Statement<NetStatementKind>, ParseError>,
) -> Result<Net, ParseError> {
    let mut statements = net.statements;
    loop {
        let line = source.next_filled_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
            return Ok(Net {
                statements,
                closing_comment: closed.comment,
                span: Some(through_closing(opening, closed.span)),
                ..net
            });
        }
        statements.push(if line.is_comment() {
            let Comment { text, span } = line.comment()?;
            NetStatement {
                kind: None,
                comment: Some(text),
                span,
            }
        } else {
            net_statement_of(statement(source, &line)?)
        });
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
    let net = Net {
        name,
        constant,
        port: None,
        comment: opened.comment,
        statements,
        closing_comment: None,
        span: None,
    };
    parse_statements(source, net, opened.span, |_, line| {
        if line.content().starts_with("inpin") {
            line.statement(inpin)
        } else {
            line.statement(pip)
        }
    })
}

/// A `net` or a `port` of version 2.
fn parse_new_net<'s>(
    source: &mut Source<'s>,
    opening: &SourceLine<'s>,
    first_line: fn(&mut &'s str) -> ModalResult<NetLine<'s>>,
) -> Result<Net, ParseError> {
    let opened = source.statement(opening, first_line)?;
    let NetLine {
        name,
        constant,
        port,
        route,
        is_open,
    } = opened.value;
    let statements = route.into_iter().map(|(route, ends)| NetStatement {
        kind: Some(NetStatementKind::Route(route)),
        comment: None,
        span: Some(opening.span_between(ends)),
    });
    let net = Net {
        name,
        constant,
        port,
        comment: opened.comment,
        statements: statements.collect(),
        closing_comment: None,
        span: None,
    };
    if !is_open {
        return Ok(Net {
            span: Some(opened.span),
            ..net
        });
    }
    parse_statements(source, net, opened.span, |source, line| {
        source.statement(line, grammar::net_statement_kind)
    })
}

fn parse_macro_item<'s>(
    source: &mut Source<'s>,
    line: &SourceLine<'s>,
) -> Result<MacroItem, ParseError> {
    Ok(if line.is_comment() {
        MacroItem::Comment(line.comment()?)
    } else if line.states(grammar::INSTANCE) {
        MacroItem::Instance(parse_new_instance(source, line)?)
    } else if line.states(grammar::NET) {
        MacroItem::Net(parse_new_net(source, line, grammar::net_line)?)
    } else if line.states(grammar::PORT) {
        MacroItem::Net(parse_new_net(source, line, grammar::port_line)?)
    } else if line.states(grammar::CHAIN) {
        MacroItem::Chain(parse_chain(line)?)
    } else {
        let expected = "`inst`, `net`, `port`, `chain` or `}`, because a macro has nothing else";
        let rest = line.content();
        return Err(unexpected(line.text, rest, line.number, expected.into()));
    })
}

/// The instance that a macro without a stated anchor is placed by.
fn only_instance(name: &str, items: &[MacroItem]) -> Result<String, ValidationError> {
    let mut instances = items.iter().filter_map(|item| match item {
        MacroItem::Instance(instance) => Some(&instance.name),
        _ => None,
    });
    let first = instances
        .next()
        .ok_or_else(|| ValidationError::NoInstance {
            name: name.to_owned(),
        })?;
    match instances.count() {
        0 => Ok(first.clone()),
        others => Err(ValidationError::SeveralInstances {
            name: name.to_owned(),
            count: others + 1,
            first: first.clone(),
        }),
    }
}

fn parse_macro<'s>(source: &mut Source<'s>, opening: &SourceLine<'s>) -> Result<Macro, ParseError> {
    let opened = opening.statement(grammar::macro_line)?;
    let (name, anchor) = opened.value;
    let mut items = Vec::new();
    loop {
        let line = source.next_filled_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
            let anchor = match anchor {
                Some(anchor) => anchor,
                None => only_instance(&name, &items).map_err(|error| ParseError::Invalid {
                    line: opening.number,
                    error,
                })?,
            };
            return Ok(Macro {
                name,
                anchor,
                comment: opened.comment,
                items,
                closing_comment: closed.comment,
                span: Some(through_closing(opened.span, closed.span)),
            });
        }
        items.push(parse_macro_item(source, &line)?);
    }
}

fn parse_chain(line: &SourceLine<'_>) -> Result<Chain, ParseError> {
    let statement = line.statement(grammar::chain)?;
    Ok(Chain {
        comment: statement.comment,
        span: Some(statement.span),
        ..statement.value
    })
}

/// The item of version 2 that starts on `line`, or `None` if it is plain FASM.
fn parse_new_item<'s>(
    source: &mut Source<'s>,
    line: &SourceLine<'s>,
) -> Result<Option<Item>, ParseError> {
    Ok(Some(if line.states(grammar::INSTANCE) {
        Item::Instance(parse_new_instance(source, line)?)
    } else if line.states(grammar::NET) {
        Item::Net(parse_new_net(source, line, grammar::net_line)?)
    } else if line.states(grammar::IMPORT) {
        let statement = line.statement(grammar::import)?;
        Item::Import(Import {
            comment: statement.comment,
            span: Some(statement.span),
            ..statement.value
        })
    } else if line.states(grammar::MACRO) {
        Item::Macro(parse_macro(source, line)?)
    } else if line.states(grammar::CHAIN) {
        Item::Chain(parse_chain(line)?)
    } else if line.states(grammar::RESERVE) {
        let statement = source.statement(line, grammar::reserve)?;
        Item::Reserve(Reserve {
            kind: statement.value,
            comment: statement.comment,
            span: Some(statement.span),
        })
    } else if line.states(grammar::PORT) {
        let expected = "another statement, because only a macro has a port";
        let rest = line.content();
        return Err(unexpected(line.text, rest, line.number, expected.into()));
    } else {
        return Ok(None);
    }))
}

/// Parses FASM++ text, or plain FASM, which is FASM++ without a header. Leaves out
/// blank lines and returns the first fault in the text.
pub fn parse_design(text: &str) -> Result<Design, ParseError> {
    parse_file(text, FileId::MAIN)
}

/// Parses a text whose spans refer to `file`.
pub(crate) fn parse_file(text: &str, file: FileId) -> Result<Design, ParseError> {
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
        file,
    };
    let mut design = Design::default();
    while let Some(line) = source.next() {
        let version = design.version();
        if line.number == 1 && line.opens("fasmpp", |c| c.is_ascii_digit()) {
            design.header = Some(parse_header(&mut source, &line)?);
            continue;
        }
        let statement = match version {
            Version::V2 => parse_new_item(&mut source, &line)?,
            Version::V1 if line.opens("inst", |c| c == '"') => {
                Some(Item::Instance(parse_instance(&mut source, &line)?))
            }
            Version::V1 if line.opens("net", |c| c == '"') => {
                Some(Item::Net(parse_net(&mut source, &line)?))
            }
            Version::V1 => None,
        };
        design.items.extend(match statement {
            Some(item) => Some(item),
            None => line.fasm()?.map(Item::Line),
        });
    }
    Ok(design)
}
