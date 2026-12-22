use crate::design::{
    Chain, Comment, Constant, CopyRef, Design, Expression, FileId, Header, Hop, Include, Instance,
    InstanceStatement, Item, LineStatement, Link, Lut, Macro, MacroItem, Net, NetStatement,
    NetStatementKind, Number, Pin, PipName, Placement, Port, PortPlace, PortRef, PortSlice,
    Reserve, ReserveKind, Route, RouteStart, Setting, SettingValue, Span, Step, Version, WireName,
};
use crate::error::{ParseError, ValidationError};
use crate::model::Annotation;
use crate::parser::{
    ValueText, annotations, expected, identifier, is_word, number, parse_line, syntax_error,
    unexpected, value,
};
use std::ops::Range;
use winnow::ascii::{digit1, line_ending, space0, space1};
use winnow::combinator::{
    alt, cut_err, delimited, dispatch, eof, fail, not, opt, peek, preceded, repeat, separated_pair,
    terminated,
};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{one_of, take_till, take_while};

pub(crate) const SETTING: &str = "attr";
pub(crate) const LUT: &str = "lut";
pub(crate) const INCLUDE: &str = "include";
pub(crate) const MACRO: &str = "macro";
pub(crate) const PLACE: &str = "place";
pub(crate) const CHAIN: &str = "chain";
pub(crate) const RESERVE: &str = "reserve";
const MOST_LEVELS: usize = 256;

struct SourceLine<'s> {
    text: &'s str,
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
        let (text, rest) = self.rest.split_at(length);
        let start = self.length - self.rest.len();
        self.rest = rest;
        self.number += 1;
        Some(SourceLine {
            text,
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
        let span = self.span(self.start + start..self.start + end);
        Ok(Statement {
            value,
            comment: comment.map(str::to_owned),
            span,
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

/// One or more of `item`, with commas between them.
fn list<'s, T>(
    item: fn(&mut &'s str) -> ModalResult<T>,
) -> impl FnMut(&mut &'s str) -> ModalResult<Vec<T>> {
    move |input| {
        let mut items = vec![item(input)?];
        while opt((space0, ',', space0)).parse_next(input)?.is_some() {
            items.push(cut_err(item).parse_next(input)?);
        }
        Ok(items)
    }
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

fn site_name(input: &mut &str) -> ModalResult<String> {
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

/// `port COPY PORT`. A name after `port` makes it a tile called `port`.
fn port_ref(input: &mut &str) -> ModalResult<PortRef> {
    let names = (string, preceded(space0, string));
    let (copy, port) =
        preceded((reserved("port"), space0, peek('"')), cut_err(names)).parse_next(input)?;
    let placement = match copy.strip_suffix("[*]") {
        Some(array) => CopyRef::All(array.to_owned()),
        None => CopyRef::One(copy),
    };
    Ok(PortRef { placement, port })
}

/// `gnd` or `vcc`. A name after it makes it a tile.
pub(crate) fn lone_constant(input: &mut &str) -> ModalResult<Constant> {
    terminated(constant, not((space0, one_of(is_word)))).parse_next(input)
}

pub(crate) fn route_start(input: &mut &str) -> ModalResult<RouteStart> {
    alt((
        preceded(peek('"'), cut_err(pin)).map(RouteStart::Pin),
        port_ref.map(RouteStart::Port),
        lone_constant.map(RouteStart::Constant),
        wire_name.map(RouteStart::Wire),
    ))
    .parse_next(input)
}

pub(crate) fn link(input: &mut &str) -> ModalResult<Link> {
    alt(("->".value(Link::Path), "~>".value(Link::Gap))).parse_next(input)
}

/// The `through` of `through SITE ENTRY EXIT`. `through WIRE` is a wire of a tile called
/// `through`.
pub(crate) fn through_word<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    let wire_alone = (
        identifier,
        space0,
        alt((link.void(), '#'.void(), end_of_line)),
    );
    terminated(
        reserved("through"),
        (space1, peek(identifier), not(wire_alone)),
    )
    .parse_next(input)
}

fn through(input: &mut &str) -> ModalResult<Step> {
    let names = (site_name, preceded(space0, name), preceded(space0, name));
    preceded(through_word, cut_err(names))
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

pub(crate) fn step(after_wire: bool) -> impl FnMut(&mut &str) -> ModalResult<Step> {
    move |input| {
        let pin = preceded(peek('"'), cut_err(pin)).map(Step::Pin);
        let port = port_ref.map(Step::Port);
        if after_wire {
            return alt((pin, port, through, wire_step)).parse_next(input);
        }
        let first_wire = wire_name.map(|WireName { tile, wire }| Step::Wire {
            tile: Some(tile),
            wire,
        });
        alt((pin, port, through, first_wire)).parse_next(input)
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
    let arrow = delimited(space0, link.context(expected("->")), space0);
    let hop = (arrow, cut_err(next_step)).map(|(link, step)| Hop { link, step });
    let hops = repeat(1.., hop).parse_next(input)?;
    Ok(NetStatementKind::Route(Route { start, hops }))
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

pub(crate) fn instance_statement(input: &mut &str) -> ModalResult<(String, String, String)> {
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

pub(crate) fn constant(input: &mut &str) -> ModalResult<Constant> {
    alt(("gnd".value(Constant::Gnd), "vcc".value(Constant::Vcc))).parse_next(input)
}

/// Where a net is. Version 1 has no ports and nothing that is `fixed`.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Scope {
    Design(Version),
    Macro,
}

impl Scope {
    fn version(self) -> Version {
        match self {
            Self::Design(version) => version,
            Self::Macro => Version::V2,
        }
    }
}

struct NetHead {
    name: String,
    constant: Option<Constant>,
    port: Option<Port>,
    fixed: bool,
}

fn port(input: &mut &str) -> ModalResult<Port> {
    let wire = (
        identifier.context(expected("a pin or a tile")),
        preceded(space0, name),
    );
    let place = alt((
        preceded(peek('"'), cut_err(pin)).map(PortPlace::Pin),
        wire.map(|(tile, wire)| {
            PortPlace::Wire(WireName {
                tile: tile.to_owned(),
                wire,
            })
        }),
    ));
    let at = (space0, keyword("at"), space0);
    preceded(
        (reserved("port"), space0),
        cut_err(separated_pair(string, at, place)),
    )
    .map(|(name, at)| Port { name, at })
    .parse_next(input)
}

fn fixed(input: &mut &str) -> ModalResult<bool> {
    opt(preceded(space0, reserved("fixed")))
        .map(|fixed| fixed.is_some())
        .parse_next(input)
}

fn net_statement(scope: Scope) -> impl FnMut(&mut &str) -> ModalResult<NetHead> {
    move |input| {
        let (name, constant) = preceded(("net", space1), (string, preceded(space0, opt(constant))))
            .parse_next(input)?;
        spaces(input)?;
        let port = match scope {
            Scope::Design(Version::V1) => None,
            Scope::Macro => opt(port).parse_next(input)?,
            Scope::Design(Version::V2) => {
                cut_err(not(reserved("port")))
                    .context(expected("{, because only a net in a macro has a port"))
                    .parse_next(input)?;
                None
            }
        };
        let fixed = scope.version() == Version::V2 && fixed.parse_next(input)?;
        preceded(space0, keyword("{")).parse_next(input)?;
        Ok(NetHead {
            name,
            constant,
            port,
            fixed,
        })
    }
}

fn include(input: &mut &str) -> ModalResult<(String, Option<String>)> {
    let prefix = preceded((space0, reserved("as"), space0), cut_err(string));
    preceded((INCLUDE, space1), (string, opt(prefix))).parse_next(input)
}

fn macro_statement(input: &mut &str) -> ModalResult<(String, String)> {
    let anchor = preceded((space0, keyword("anchor"), space0), string);
    let brace = preceded(space0, keyword("{"));
    preceded((MACRO, space1), terminated((string, anchor), brace)).parse_next(input)
}

fn placement(input: &mut &str) -> ModalResult<Placement> {
    let (macro_name, name, sites, fixed) = preceded(
        (PLACE, space1),
        (
            string,
            preceded((space0, keyword("as"), space0), string),
            preceded((space0, keyword("at"), space0), list(site_name)),
            fixed,
        ),
    )
    .parse_next(input)?;
    Ok(Placement {
        macro_name,
        name,
        sites,
        fixed,
        comment: None,
        span: None,
    })
}

fn port_slice(input: &mut &str) -> ModalResult<PortSlice> {
    let index = |input: &mut &str| {
        delimited(space0, digit1.parse_to::<u32>(), space0)
            .context(expected("the number of a port, up to 4294967295"))
            .parse_next(input)
    };
    let range = (index, opt(preceded(':', cut_err(index))))
        .map(|(first, last)| (first, last.unwrap_or(first)));
    let closing = ']'.context(expected("`:` or `]`"));
    (name, opt(delimited('[', cut_err(range), cut_err(closing))))
        .map(|(name, range)| PortSlice { name, range })
        .parse_next(input)
}

fn chain(input: &mut &str) -> ModalResult<Chain> {
    let (array, from) =
        preceded((CHAIN, space1), (string, preceded(space0, port_slice))).parse_next(input)?;
    (space0, keyword("->"), space0).parse_next(input)?;
    let right_side = *input;
    let to = port_slice.parse_next(input)?;
    if to.port_count() != from.port_count() {
        *input = right_side;
        return fail
            .context(expected("as many ports as there are before the `->`"))
            .parse_next(input);
    }
    Ok(Chain {
        array,
        from,
        to,
        comment: None,
        span: None,
    })
}

/// `reserve TILE to` without a second tile is a wire called `to`.
fn reserve(input: &mut &str) -> ModalResult<ReserveKind> {
    let tile = || identifier.map(str::to_owned);
    let except = preceded((space0, reserved("except"), space0), cut_err(list(name)));
    let region = (
        separated_pair(tile(), (space1, "to", space1), tile()),
        opt(except),
    )
        .map(|((from, to), except)| ReserveKind::Region {
            from,
            to,
            except: except.unwrap_or_default(),
        });
    let wire = separated_pair(tile(), space1, tile())
        .map(|(tile, wire)| ReserveKind::Wire(WireName { tile, wire }));
    let site = site_name.map(ReserveKind::Site);
    preceded((RESERVE, space1), alt((region, wire, site))).parse_next(input)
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
                span: Some(through_closing(opened.span, closed.span)),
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
        span: Some(statement.span),
    })
}

fn parse_net(
    source: &mut Source<'_>,
    opening: &SourceLine<'_>,
    scope: Scope,
) -> Result<Net, ParseError> {
    let version = scope.version();
    let opened = opening.statement(net_statement(scope))?;
    let NetHead {
        name,
        constant,
        port,
        fixed,
    } = opened.value;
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
                port,
                fixed,
                comment: opened.comment,
                statements,
                closing_comment: closed.comment,
                span: Some(through_closing(opened.span, closed.span)),
            });
        }
        statements.push(if line.is_comment() {
            let Comment { text, span } = line.comment()?;
            NetStatement {
                kind: None,
                comment: Some(text),
                span,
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

fn parse_placement(line: &SourceLine<'_>) -> Result<Placement, ParseError> {
    let statement = line.statement(placement)?;
    Ok(Placement {
        comment: statement.comment,
        span: Some(statement.span),
        ..statement.value
    })
}

fn parse_chain(line: &SourceLine<'_>) -> Result<Chain, ParseError> {
    let statement = line.statement(chain)?;
    Ok(Chain {
        comment: statement.comment,
        span: Some(statement.span),
        ..statement.value
    })
}

fn parse_macro_item(
    source: &mut Source<'_>,
    line: &SourceLine<'_>,
) -> Result<MacroItem, ParseError> {
    Ok(if line.is_comment() {
        MacroItem::Comment(line.comment()?)
    } else if line.states("inst") {
        MacroItem::Instance(parse_instance(source, line, Version::V2)?)
    } else if line.states("net") {
        MacroItem::Net(parse_net(source, line, Scope::Macro)?)
    } else if line.states(PLACE) {
        MacroItem::Place(parse_placement(line)?)
    } else if line.states(CHAIN) {
        MacroItem::Chain(parse_chain(line)?)
    } else {
        let expected = "`inst`, `net`, `place`, `chain` or `}`, because a macro has nothing else";
        let rest = line.content();
        return Err(unexpected(line.text, rest, line.number, expected.into()));
    })
}

fn parse_macro(source: &mut Source<'_>, opening: &SourceLine<'_>) -> Result<Macro, ParseError> {
    let opened = opening.statement(macro_statement)?;
    let (name, anchor) = opened.value;
    let mut items = Vec::new();
    loop {
        let line = source.next_filled_or("`}`")?;
        if line.closes() {
            let closed = line.statement(close)?;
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

/// The item of version 2 that starts on `line`, or `None` if version 1 has it too.
fn parse_new_item(
    source: &mut Source<'_>,
    line: &SourceLine<'_>,
) -> Result<Option<Item>, ParseError> {
    Ok(Some(if line.states(INCLUDE) {
        let statement = line.statement(include)?;
        let (path, prefix) = statement.value;
        Item::Include(Include {
            path,
            prefix,
            comment: statement.comment,
            included: None,
            span: Some(statement.span),
        })
    } else if line.states(MACRO) {
        Item::Macro(parse_macro(source, line)?)
    } else if line.states(PLACE) {
        Item::Place(parse_placement(line)?)
    } else if line.states(CHAIN) {
        Item::Chain(parse_chain(line)?)
    } else if line.states(RESERVE) {
        let statement = line.statement(reserve)?;
        Item::Reserve(Reserve {
            kind: statement.value,
            comment: statement.comment,
            span: Some(statement.span),
        })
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
        } else if line.opens("inst", |c| c == '"') {
            let instance = parse_instance(&mut source, &line, version)?;
            design.items.push(Item::Instance(instance));
        } else if line.opens("net", |c| c == '"') {
            let net = parse_net(&mut source, &line, Scope::Design(version))?;
            design.items.push(Item::Net(net));
        } else if version == Version::V2
            && let Some(item) = parse_new_item(&mut source, &line)?
        {
            design.items.push(item);
        } else {
            design.items.extend(line.fasm()?.map(Item::Line));
        }
    }
    Ok(design)
}
