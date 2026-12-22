use crate::design::{
    Constant, Design, Expression, Header, Instance, InstanceStatement, Item, LineStatement, Lut,
    Net, NetStatement, NetStatementKind, Number, Pin, PipName, Route, RouteStart, Setting,
    SettingValue, Span, Step, Version, WireName,
};
use crate::error::{ParseError, ValidationError};
use crate::parser::{
    ValueText, expected, identifier, is_word, number, parse_line, syntax_error, value,
};
use std::ops::Range;
use winnow::ascii::{digit1, line_ending, space0, space1};
use winnow::combinator::{
    alt, cut_err, delimited, dispatch, eof, fail, not, opt, peek, preceded, repeat, terminated,
};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{one_of, take_till, take_while};

const SETTING: &str = "attr";
const LUT: &str = "lut";
const MOST_LEVELS: usize = 256;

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

    /// Whether the line is a `keyword` statement and not a feature called `keyword`.
    fn states(&self, keyword: &str) -> bool {
        self.opens(keyword, |c| {
            !matches!(c, '=' | '[' | '{' | '#' | '\r' | '\n')
        })
    }

    fn is_blank(&self) -> bool {
        matches!(self.content(), "" | "\n" | "\r\n" | "\r")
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
        let place = Place {
            line: self.number,
            bytes: self.start + start..self.start + end,
        };
        Ok(Statement {
            value,
            comment: comment.map(str::to_owned),
            place,
        })
    }

    /// The FASM on the line, or `None` when it is blank.
    fn fasm(&self) -> Result<Option<LineStatement>, ParseError> {
        let line = parse_line(&mut { self.text }, self.number)?;
        if line.is_blank() {
            return Ok(None);
        }
        let start = self.start + self.text.len() - self.content().len();
        let place = Place {
            line: self.number,
            bytes: start..start + self.content().trim_end().len(),
        };
        Ok(Some(LineStatement {
            line,
            span: Some(place.into()),
        }))
    }
}

struct Statement<T> {
    value: T,
    comment: Option<String>,
    place: Place,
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

fn dotted_name(description: &'static str) -> impl FnMut(&mut &str) -> ModalResult<String> {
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

fn site_name(input: &mut &str) -> ModalResult<String> {
    dotted_name("a site name").parse_next(input)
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

fn wire_name(input: &mut &str) -> ModalResult<WireName> {
    let wire = identifier.context(expected(
        "a wire name, because the first wire of a route needs its tile, as in `TILE WIRE`",
    ));
    let tile = identifier.context(expected("a pin or a tile"));
    let (tile, wire) = (tile, preceded(space0, wire)).parse_next(input)?;
    Ok(WireName {
        tile: tile.to_owned(),
        wire: wire.to_owned(),
    })
}

fn route_start(input: &mut &str) -> ModalResult<RouteStart> {
    let alone = not((space0, one_of(is_word)));
    alt((
        preceded(peek('"'), cut_err(pin)).map(RouteStart::Pin),
        terminated(constant, alone).map(RouteStart::Constant),
        wire_name.map(RouteStart::Wire),
    ))
    .parse_next(input)
}

/// `through SITE ENTRY EXIT`. `through WIRE` is a wire of a tile called `through`.
fn through(input: &mut &str) -> ModalResult<Step> {
    let wire_alone = (
        identifier,
        space0,
        alt(("->".void(), '#'.void(), end_of_line)),
    );
    let names = (site_name, preceded(space0, name), preceded(space0, name));
    preceded(
        (
            reserved("through"),
            space1,
            peek(identifier),
            not(wire_alone),
        ),
        cut_err(names),
    )
    .map(|(site, entry, exit)| Step::Through { site, entry, exit })
    .parse_next(input)
}

fn wire_step(input: &mut &str) -> ModalResult<Step> {
    let first = identifier.context(expected("a pin, a wire or `through`"));
    let names = (first, opt(preceded(space0, identifier))).parse_next(input)?;
    let (tile, wire) = match names {
        (tile, Some(wire)) => (Some(tile.to_owned()), wire),
        (wire, None) => (None, wire),
    };
    Ok(Step::Wire {
        tile,
        wire: wire.to_owned(),
    })
}

fn step(after_wire: bool) -> impl FnMut(&mut &str) -> ModalResult<Step> {
    move |input| {
        let pin = preceded(peek('"'), cut_err(pin)).map(Step::Pin);
        if after_wire {
            return alt((pin, through, wire_step)).parse_next(input);
        }
        let first_wire = wire_name.map(|WireName { tile, wire }| Step::Wire {
            tile: Some(tile),
            wire,
        });
        alt((pin, through, first_wire)).parse_next(input)
    }
}

fn route(input: &mut &str) -> ModalResult<NetStatementKind> {
    let start = preceded((reserved("route"), space0), route_start).parse_next(input)?;
    let mut after_wire = matches!(start, RouteStart::Wire(_));
    let next_step = |input: &mut &str| {
        let next = step(after_wire).parse_next(input)?;
        after_wire |= matches!(next, Step::Wire { .. });
        Ok(next)
    };
    let arrow = (space0, keyword("->"), space0);
    let steps = repeat(1.., preceded(arrow, cut_err(next_step))).parse_next(input)?;
    Ok(NetStatementKind::Route(Route { start, steps }))
}

fn net_statement_kind(input: &mut &str) -> ModalResult<NetStatementKind> {
    dispatch! {
        peek(take_while(0.., is_word));
        "outpin" => outpin,
        "inpin" => inpin,
        "pip" => pip,
        "route" => route,
        _ => fail.context(expected("`outpin`, `inpin`, `pip`, `route` or `}`")),
    }
    .parse_next(input)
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

fn setting<'s>(input: &mut &'s str) -> ModalResult<(String, SettingText<'s>)> {
    preceded(
        (reserved(SETTING), space0),
        (
            dotted_name("a setting name"),
            preceded((space0, keyword("="), space0), setting_value),
        ),
    )
    .parse_next(input)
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
    let constant = terminated(one_of(['0', '1']), not(one_of(is_word)));
    cut_err(alt((
        constant.map(|digit| Expression::Constant(digit == '1')),
        identifier.map(|input| Expression::Input(input.to_owned())),
        fail.context(expected("a LUT input, `0`, `1`, `~` or `(`")),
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
    preceded(
        (reserved(LUT), space0),
        (
            name,
            preceded(space0, name),
            preceded((space0, keyword("="), space0), function),
        ),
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

fn constant(input: &mut &str) -> ModalResult<Constant> {
    alt(("gnd".value(Constant::Gnd), "vcc".value(Constant::Vcc))).parse_next(input)
}

fn net_statement(input: &mut &str) -> ModalResult<(String, Option<Constant>)> {
    let (name, constant, _) = preceded(
        ("net", space1),
        (
            string,
            preceded(space0, opt(constant)),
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
    let first_line = first.statement(version)?;
    let digits = first_line.value;
    let line = source.next_filled_or("`design`")?;
    let design_line = line.statement(design_statement)?;
    let (name, part) = design_line.value;
    let version = match digits.trim_start_matches('0') {
        "1" => Version::V1,
        "2" => Version::V2,
        _ => {
            return Err(ParseError::Invalid {
                line: first.number,
                error: ValidationError::UnsupportedVersion {
                    version: digits.to_owned(),
                },
            });
        }
    };
    Ok(Header {
        version,
        name,
        part,
        version_comment: first_line.comment,
        design_comment: design_line.comment,
    })
}

fn parse_setting(line: &SourceLine<'_>) -> Result<Setting, ParseError> {
    let statement = line.statement(setting)?;
    let (name, text) = statement.value;
    let value = text.validate().map_err(|error| ParseError::Invalid {
        line: line.number,
        error,
    })?;
    Ok(Setting {
        name,
        value,
        comment: statement.comment,
        span: Some(statement.place.into()),
    })
}

fn parse_lut(line: &SourceLine<'_>) -> Result<Lut, ParseError> {
    let statement = line.statement(lut)?;
    let (name, output, function) = statement.value;
    Ok(Lut {
        name,
        output,
        function,
        comment: statement.comment,
        span: Some(statement.place.into()),
    })
}

fn parse_instance(
    source: &mut Source<'_>,
    opening: &SourceLine<'_>,
    version: Version,
) -> Result<Instance, ParseError> {
    let opened = opening.statement(instance_statement)?;
    let (name, site_type, site) = opened.value;
    let mut statements = Vec::new();
    loop {
        let line = source.next_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
            return Ok(Instance {
                name,
                site_type,
                site,
                comment: opened.comment,
                statements,
                closing_comment: closed.comment,
                span: Some(opened.place.through(closed.place)),
            });
        }
        if version == Version::V2 && line.states(SETTING) {
            statements.push(InstanceStatement::Setting(parse_setting(&line)?));
        } else if version == Version::V2 && line.states(LUT) {
            statements.push(InstanceStatement::Lut(parse_lut(&line)?));
        } else {
            statements.extend(line.fasm()?.map(InstanceStatement::Line));
        }
    }
}

fn parse_net_statement(
    line: &SourceLine<'_>,
    kind: impl FnMut(&mut &str) -> ModalResult<NetStatementKind>,
) -> Result<NetStatement, ParseError> {
    let statement = line.statement(kind)?;
    Ok(NetStatement {
        kind: Some(statement.value),
        comment: statement.comment,
        span: Some(statement.place.into()),
    })
}

fn parse_net(
    source: &mut Source<'_>,
    opening: &SourceLine<'_>,
    version: Version,
) -> Result<Net, ParseError> {
    let opened = opening.statement(net_statement)?;
    let (name, constant) = opened.value;
    let mut statements = Vec::new();
    if version == Version::V1 && constant.is_none() {
        let line = source.next_filled_or("`outpin`")?;
        statements.push(parse_net_statement(&line, outpin)?);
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
                span: Some(opened.place.through(closed.place)),
            });
        }
        statements.push(if line.content().starts_with('#') {
            let remark = line.statement(comment)?;
            NetStatement {
                kind: None,
                comment: Some(remark.value.to_owned()),
                span: Some(remark.place.into()),
            }
        } else if version == Version::V2 {
            parse_net_statement(&line, net_statement_kind)?
        } else if line.content().starts_with("inpin") {
            parse_net_statement(&line, inpin)?
        } else {
            parse_net_statement(&line, pip)?
        });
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
            let instance = parse_instance(&mut source, &line, design.version())?;
            design.items.push(Item::Instance(instance));
        } else if line.opens("net", |c| c == '"') {
            let net = parse_net(&mut source, &line, design.version())?;
            design.items.push(Item::Net(net));
        } else {
            design.items.extend(line.fasm()?.map(Item::Line));
        }
    }
    Ok(design)
}
