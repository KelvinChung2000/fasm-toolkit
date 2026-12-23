//! The statements of version 2 that are not plain FASM.

use crate::design::{
    Chain, Constant, Direction, Hop, Import, Link, NetStatementKind, Pin, PipName, Place, Port,
    PortPlace, PortSlice, ReserveKind, Route, RouteEnd, RouteStart, Step, Steps, WireName,
};
use crate::design_parser::{is_name, name, site_name, spaces, string};
use crate::parser::{expected, identifier, is_word};
use std::num::NonZeroU32;
use winnow::ascii::{digit1, space0, space1};
use winnow::combinator::{
    alt, cut_err, delimited, fail, not, opt, peek, preceded, separated_pair, terminated,
};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{one_of, take_while};

pub(crate) const IMPORT: &str = "import";
pub(crate) const MACRO: &str = "macro";
pub(crate) const INSTANCE: &str = "inst";
pub(crate) const NET: &str = "net";
pub(crate) const PORT: &str = "port";
pub(crate) const CHAIN: &str = "chain";
pub(crate) const RESERVE: &str = "reserve";
pub(crate) const OUTPIN: &str = "outpin";
pub(crate) const INPIN: &str = "inpin";
pub(crate) const PIP: &str = "pip";
pub(crate) const EVERY_COPY: &str = "[*]";

fn starts_plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$')
}

/// The length of the name without quotes at the start of `text`. Its brackets are in pairs.
fn plain_length(text: &str) -> usize {
    let bytes = text.as_bytes();
    if !bytes.first().copied().is_some_and(starts_plain) {
        return 0;
    }
    let mut depth = 0_usize;
    let mut length = 0;
    for (index, &byte) in bytes.iter().enumerate() {
        depth = match byte {
            b'[' => depth + 1,
            b']' if depth > 0 => depth - 1,
            b'.' | b'/' => depth,
            _ if starts_plain(byte) => depth,
            _ => break,
        };
        if depth == 0 {
            length = index + 1;
        }
    }
    length
}

/// Whether the text of a design can have `name` without quotes.
pub(crate) fn is_plain(name: &str) -> bool {
    !name.is_empty() && plain_length(name) == name.len()
}

/// Whether the text can have `name` without quotes after the `.` of a pin or a port.
pub(crate) fn is_plain_pin(name: &str) -> bool {
    is_plain(name) && !name.contains(['.', '/'])
}

pub(crate) fn plain<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    let (token, rest) = input.split_at(plain_length(input));
    if token.is_empty() {
        return fail.parse_next(input);
    }
    *input = rest;
    Ok(token)
}

/// A name that the design chooses, with or without quotes.
fn chosen_name(input: &mut &str, description: &'static str) -> ModalResult<String> {
    if input.starts_with('"') {
        return cut_err(string).parse_next(input);
    }
    plain
        .map(str::to_owned)
        .context(expected(description))
        .parse_next(input)
}

pub(crate) fn design_name(input: &mut &str) -> ModalResult<String> {
    chosen_name(input, "a name")
}

fn symbol<'s>(text: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
    text.context(expected(text))
}

fn word<'s>(text: &'static str) -> impl ModalParser<&'s str, &'s str, ContextError> {
    terminated(text, not(one_of(is_word))).context(expected(text))
}

/// Fails at `at` and says what was `expected` there.
fn fail_at<'s, T>(input: &mut &'s str, at: &'s str, description: &'static str) -> ModalResult<T> {
    *input = at;
    cut_err(fail)
        .context(expected(description))
        .parse_next(input)
}

fn breaks(input: &mut &str) -> ModalResult<()> {
    take_while(0.., [' ', '\t', '\r', '\n'])
        .void()
        .parse_next(input)
}

/// `[ITEM, ITEM]`, which can go on over several lines and have a comma after the last item.
fn list<'s, T>(
    item: impl ModalParser<&'s str, T, ContextError>,
) -> impl ModalParser<&'s str, Vec<T>, ContextError> {
    let mut item = cut_err(item);
    let closing = "`,` or `]`. A comment goes after the list";
    move |input: &mut &'s str| {
        ('[', breaks).parse_next(input)?;
        let mut items = vec![item.parse_next(input)?];
        loop {
            breaks.parse_next(input)?;
            let comma = opt(terminated(',', breaks)).parse_next(input)?;
            if opt(']').parse_next(input)?.is_some() {
                return Ok(items);
            }
            if comma.is_none() {
                return cut_err(fail).context(expected(closing)).parse_next(input);
            }
            items.push(item.parse_next(input)?);
        }
    }
}

/// One item, or a list.
fn one_or_list<'s, T>(
    item: fn(&mut &'s str) -> ModalResult<T>,
) -> impl ModalParser<&'s str, Vec<T>, ContextError> {
    alt((preceded(peek('['), list(item)), item.map(|item| vec![item])))
}

pub(crate) fn constant(input: &mut &str) -> ModalResult<Constant> {
    let literal = alt(("1'b0".value(Constant::Gnd), "1'b1".value(Constant::Vcc)));
    terminated(literal, not(one_of(is_word))).parse_next(input)
}

/// What a name in a path refers to, as far as its text tells.
enum Reference {
    Pin(Pin),
    EveryCopy(Pin),
    Wire {
        tile: Option<String>,
        wire: String,
    },
    Through {
        site: String,
        entry: String,
        exit: String,
    },
}

const PIN: &str = "a pin or a port after the `.`";

fn pin_name(input: &mut &str) -> ModalResult<String> {
    let start = *input;
    let name = cut_err(|input: &mut &str| chosen_name(input, PIN)).parse_next(input)?;
    if !start.starts_with('"') && !is_plain_pin(&name) {
        return fail_at(
            input,
            start,
            "a pin or a port in quotes, because it has a `.` or a `/`",
        );
    }
    Ok(name)
}

/// The rest of a pin or a port of `instance`, after a name in quotes or a `[*]`.
fn pin_of(input: &mut &str, instance: String, is_every_copy: bool) -> ModalResult<Reference> {
    cut_err('.'.context(expected("`.` and a pin or a port"))).parse_next(input)?;
    let name = pin_name.parse_next(input)?;
    let pin = Pin { instance, name };
    Ok(match is_every_copy {
        true => Reference::EveryCopy(pin),
        false => Reference::Pin(pin),
    })
}

/// A pin or a port has its instance before the last `.`. A wire has its tile before the `/`.
fn reference(input: &mut &str) -> ModalResult<Reference> {
    let start = *input;
    if start.starts_with('"') {
        let instance = cut_err(string).parse_next(input)?;
        let is_every_copy = opt(EVERY_COPY).parse_next(input)?.is_some();
        return pin_of(input, instance, is_every_copy);
    }
    let owner = plain
        .context(expected("a pin or a wire"))
        .parse_next(input)?;
    match input.as_bytes().first() {
        Some(b'(') => return through(input, start),
        Some(b'[') if opt(EVERY_COPY).parse_next(input)?.is_some() => {
            return pin_of(input, owner.to_owned(), true);
        }
        Some(b'"') if owner.ends_with('.') => {
            let instance = owner[..owner.len() - 1].to_owned();
            let name = pin_name.parse_next(input)?;
            return Ok(Reference::Pin(Pin { instance, name }));
        }
        _ => {}
    }
    let split = (owner.bytes()).rposition(|byte| matches!(byte, b'.' | b'/'));
    let Some(split) = split else {
        if !is_name(owner) {
            return fail_at(input, start, "a pin or a wire");
        }
        let wire = owner.to_owned();
        return Ok(Reference::Wire { tile: None, wire });
    };
    let (before, after) = (&owner[..split], &owner[split + 1..]);
    if owner.as_bytes()[split] == b'.' {
        if !is_plain_pin(after) {
            return fail_at(input, &start[split + 1..], PIN);
        }
        return Ok(Reference::Pin(Pin {
            instance: before.to_owned(),
            name: after.to_owned(),
        }));
    }
    if !is_name(before) {
        return fail_at(input, start, "a tile before the `/`");
    }
    if !is_name(after) {
        return fail_at(input, &start[split + 1..], "a wire after the `/`");
    }
    Ok(Reference::Wire {
        tile: Some(before.to_owned()),
        wire: after.to_owned(),
    })
}

fn through<'s>(input: &mut &'s str, start: &'s str) -> ModalResult<Reference> {
    *input = start;
    let ends = (
        delimited(space0, name, space0),
        preceded(symbol("->"), delimited(space0, name, space0)),
    );
    let (site, (entry, exit)) =
        cut_err((site_name, delimited('(', ends, symbol(")")))).parse_next(input)?;
    Ok(Reference::Through { site, entry, exit })
}

fn pin(input: &mut &str) -> ModalResult<Pin> {
    let start = *input;
    match reference.parse_next(input)? {
        Reference::Pin(pin) => Ok(pin),
        _ => fail_at(input, start, "a pin, as in `INSTANCE.PIN`"),
    }
}

const WIRE_WITH_TILE: &str =
    "the tile of the wire, as in `TILE/WIRE`, because the path has no wire before it";

pub(crate) fn route_start(input: &mut &str) -> ModalResult<RouteStart> {
    if let Some(constant) = opt(constant).parse_next(input)? {
        return Ok(RouteStart::Constant(constant));
    }
    let start = *input;
    match reference.parse_next(input)? {
        Reference::Pin(pin) => Ok(RouteStart::Pin(pin)),
        Reference::Wire {
            tile: Some(tile),
            wire,
        } => Ok(RouteStart::Wire(WireName { tile, wire })),
        Reference::Wire { tile: None, .. } => fail_at(input, start, WIRE_WITH_TILE),
        Reference::EveryCopy(_) => {
            fail_at(input, start, "one copy, because a path starts at one port")
        }
        Reference::Through { .. } => fail_at(
            input,
            start,
            "a pin, a port, a wire, `1'b0` or `1'b1`, because no path starts inside a site",
        ),
    }
}

fn route_end(input: &mut &str) -> ModalResult<RouteEnd> {
    let start = *input;
    match reference.parse_next(input)? {
        Reference::Pin(pin) => Ok(RouteEnd::Pin(pin)),
        Reference::EveryCopy(pin) => Ok(RouteEnd::EveryCopy(pin)),
        _ => fail_at(input, start, "a pin or a port"),
    }
}

pub(crate) fn step(input: &mut &str, is_after_wire: bool) -> ModalResult<Step> {
    if input.starts_with('[') {
        return list(route_end).map(Step::Ends).parse_next(input);
    }
    let start = *input;
    match cut_err(reference).parse_next(input)? {
        Reference::Pin(pin) => Ok(Step::Pin(pin)),
        Reference::EveryCopy(pin) => Ok(Step::Ends(vec![RouteEnd::EveryCopy(pin)])),
        Reference::Through { site, entry, exit } => Ok(Step::Through { site, entry, exit }),
        Reference::Wire { tile: None, .. } if !is_after_wire => {
            fail_at(input, start, WIRE_WITH_TILE)
        }
        Reference::Wire { tile, wire } => Ok(Step::Wire { tile, wire }),
    }
}

pub(crate) fn link(input: &mut &str) -> ModalResult<Link> {
    alt(("->".value(Link::Path), "~>".value(Link::Gap)))
        .context(expected("`->` or `~>`"))
        .parse_next(input)
}

fn route_from(input: &mut &str, start: RouteStart) -> ModalResult<Route> {
    let mut is_after_wire = matches!(start, RouteStart::Wire(_));
    let mut next = delimited(space0, link, space0);
    let mut hops = Vec::new();
    let mut following = Some(next.parse_next(input)?);
    while let Some(link) = following {
        let step = step(input, is_after_wire)?;
        is_after_wire |= matches!(step, Step::Wire { .. });
        let is_last = matches!(step, Step::Ends(_));
        hops.push(Hop { link, step });
        let end = *input;
        following = opt(next.by_ref()).parse_next(input)?;
        if is_last && following.is_some() {
            return fail_at(
                input,
                end,
                "the end of the path, because it has several ends",
            );
        }
    }
    Ok(Route { start, hops })
}

fn route(input: &mut &str) -> ModalResult<Route> {
    let start = route_start.parse_next(input)?;
    route_from(input, start)
}

fn pip(input: &mut &str) -> ModalResult<PipName> {
    let tile = identifier.context(expected("a tile"));
    let slash = '/'.context(expected("`/` and a wire, as in `TILE/WIRE`"));
    let (tile, _, source, _, destination) =
        (tile, slash, name, (space0, symbol("->"), space0), name).parse_next(input)?;
    Ok(PipName {
        tile: tile.to_owned(),
        source,
        destination,
    })
}

pub(crate) fn net_statement_kind(input: &mut &str) -> ModalResult<NetStatementKind> {
    let is_start = |byte: &u8| starts_plain(*byte) || *byte == b'"';
    if !input.as_bytes().first().is_some_and(is_start) {
        return fail
            .context(expected("`outpin`, `inpin`, `pip`, a path or `}`"))
            .parse_next(input);
    }
    let is_statement = |keyword: &str| {
        (input.strip_prefix(keyword)).is_some_and(|after| after.starts_with([' ', '\t']))
    };
    if is_statement(PIP) {
        return preceded((PIP, space1), pip)
            .map(NetStatementKind::Pip)
            .parse_next(input);
    }
    if is_statement(OUTPIN) {
        return preceded((OUTPIN, space1), pin)
            .map(NetStatementKind::Outpin)
            .parse_next(input);
    }
    if is_statement(INPIN) {
        return preceded((INPIN, space1), pin)
            .map(NetStatementKind::Inpin)
            .parse_next(input);
    }
    route.map(NetStatementKind::Route).parse_next(input)
}

/// The text of a `net` or `port` line up to its comment.
pub(crate) struct NetLine<'s> {
    pub name: String,
    pub constant: Option<Constant>,
    pub port: Option<Port>,
    /// The path on the line, and the text from its start and from its end on.
    pub route: Option<(Route, [&'s str; 2])>,
    /// Whether statements follow, up to a `}`.
    pub is_open: bool,
}

fn opening(input: &mut &str) -> ModalResult<bool> {
    (opt(preceded(space0, '{')).map(|brace| brace.is_some())).parse_next(input)
}

pub(crate) fn net_line<'s>(input: &mut &'s str) -> ModalResult<NetLine<'s>> {
    let name = preceded((NET, space1), design_name).parse_next(input)?;
    let mut net = NetLine {
        name,
        constant: None,
        port: None,
        route: None,
        is_open: false,
    };
    spaces(input)?;
    if opt('=').parse_next(input)?.is_none() {
        cut_err('{'.context(expected("`=` or `{`"))).parse_next(input)?;
        net.is_open = true;
        return Ok(net);
    }
    spaces(input)?;
    let declared = opt(terminated(constant, (space0, '{'))).parse_next(input)?;
    if declared.is_some() {
        net.constant = declared;
        net.is_open = true;
        return Ok(net);
    }
    let start = *input;
    let route = cut_err(route).parse_next(input)?;
    net.route = Some((route, [start, *input]));
    Ok(net)
}

pub(crate) fn port_line<'s>(input: &mut &'s str) -> ModalResult<NetLine<'s>> {
    let port = preceded((PORT, space1), design_name).parse_next(input)?;
    (space0, symbol("="), space0).parse_next(input)?;
    let start = *input;
    let (at, route_start) = match cut_err(reference).parse_next(input)? {
        Reference::Pin(pin) => (PortPlace::Pin(pin.clone()), RouteStart::Pin(pin)),
        Reference::Wire {
            tile: Some(tile),
            wire,
        } => {
            let wire = WireName { tile, wire };
            (PortPlace::Wire(wire.clone()), RouteStart::Wire(wire))
        }
        _ => {
            return fail_at(
                input,
                start,
                "a pin or a wire with its tile, as in `INSTANCE.PIN` or `TILE/WIRE`",
            );
        }
    };
    let mut net = NetLine {
        name: port.clone(),
        constant: None,
        port: Some(Port { name: port, at }),
        route: None,
        is_open: false,
    };
    if peek(opt((space0, link))).parse_next(input)?.is_some() {
        let route = route_from(input, route_start)?;
        net.route = Some((route, [start, *input]));
        return Ok(net);
    }
    let other_name =
        opt(preceded((space1, word("as"), space0), cut_err(design_name))).parse_next(input)?;
    net.name = other_name.unwrap_or(net.name);
    net.constant = opt(preceded(space1, constant)).parse_next(input)?;
    net.is_open = match net.constant {
        Some(_) => cut_err(preceded(space0, symbol("{")))
            .value(true)
            .parse_next(input)?,
        None => opening.parse_next(input)?,
    };
    Ok(net)
}

fn number(input: &mut &str) -> ModalResult<NonZeroU32> {
    digit1
        .parse_to::<NonZeroU32>()
        .context(expected("a number from 1 to 4294967295"))
        .parse_next(input)
}

fn direction(input: &mut &str) -> ModalResult<Direction> {
    take_while(1.., is_word)
        .verify_map(|word| (Direction::ALL.into_iter()).find(|one| one.keyword() == word))
        .context(expected("`up`, `down`, `left` or `right`"))
        .parse_next(input)
}

/// `<COUNT, DIRECTION: DISTANCE>`.
fn steps(input: &mut &str) -> ModalResult<(Option<NonZeroU32>, Direction, NonZeroU32)> {
    let comma = (
        space0,
        ','.context(expected("`,` and a step such as `up: 1`")),
        space0,
    );
    let count = opt(terminated(
        preceded(peek(one_of(|c: char| c.is_ascii_digit())), cut_err(number)),
        cut_err(comma),
    ));
    let step = separated_pair(direction, (space0, symbol(":"), space0), number);
    delimited(
        ('<', space0),
        cut_err((count, step)),
        cut_err((space0, symbol(">"))),
    )
    .map(|(count, (direction, distance))| (count, direction, distance))
    .parse_next(input)
}

fn sites(input: &mut &str) -> ModalResult<Place> {
    if input.starts_with('[') {
        return list(site_name).map(Place::Sites).parse_next(input);
    }
    if !input.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return fail
            .context(expected("a site, as in `TYPE(SITE)`, or a list of sites"))
            .parse_next(input);
    }
    site_name.map(Place::Site).parse_next(input)
}

/// The text of an `inst` line up to its comment.
pub(crate) struct InstanceLine {
    pub name: String,
    pub kind: String,
    pub place: Place,
    pub is_open: bool,
}

pub(crate) fn instance_line(input: &mut &str) -> ModalResult<InstanceLine> {
    let name = preceded((INSTANCE, space1), design_name).parse_next(input)?;
    let kind = preceded((space0, symbol("="), space0), design_name).parse_next(input)?;
    let steps = preceded(space0, opt(steps)).parse_next(input)?;
    (space0, '('.context(expected("`<` or `(`")), space0).parse_next(input)?;
    let place = match steps {
        None => cut_err(sites).parse_next(input)?,
        Some((count, direction, distance)) => Place::Steps(Steps {
            count,
            direction,
            distance,
            start: chosen_name(input, "a site or an instance to start from")?,
        }),
    };
    (space0, symbol(")")).parse_next(input)?;
    let is_open = opening.parse_next(input)?;
    Ok(InstanceLine {
        name,
        kind,
        place,
        is_open,
    })
}

/// The name of the macro, and the anchor if the text has it.
pub(crate) fn macro_line(input: &mut &str) -> ModalResult<(String, Option<String>)> {
    let anchor = delimited(
        ('<', space0),
        cut_err(design_name),
        cut_err((space0, symbol(">"))),
    );
    let names = (design_name, opt(preceded(space0, anchor)));
    delimited(
        (MACRO, space1),
        names,
        (space0, '{'.context(expected("`<` or `{`"))),
    )
    .parse_next(input)
}

pub(crate) fn import(input: &mut &str) -> ModalResult<Import> {
    let prefix = preceded((space0, word("as"), space0), cut_err(design_name));
    let (path, prefix) = preceded((IMPORT, space1), (string, opt(prefix))).parse_next(input)?;
    Ok(Import {
        path,
        prefix,
        comment: None,
        imported: None,
        span: None,
    })
}

pub(crate) fn port_range(input: &mut &str) -> ModalResult<(u32, u32)> {
    let index = |input: &mut &str| {
        delimited(space0, digit1.parse_to::<u32>(), space0)
            .context(expected("the number of a port, up to 4294967295"))
            .parse_next(input)
    };
    let range = (index, opt(preceded(':', cut_err(index))))
        .map(|(first, last)| (first, last.unwrap_or(first)));
    let closing = ']'.context(expected("`:` or `]`"));
    delimited('[', cut_err(range), cut_err(closing)).parse_next(input)
}

/// The array and the ports of `ARRAY.PORT[3:1]`.
fn array_ports(input: &mut &str) -> ModalResult<(String, PortSlice)> {
    let start = *input;
    let Reference::Pin(Pin {
        instance: array,
        name,
    }) = reference.parse_next(input)?
    else {
        return fail_at(
            input,
            start,
            "ports of an array, as in `ARRAY.PORT` or `ARRAY.PORT[3:1]`",
        );
    };
    let read = &start[..start.len() - input.len()];
    let bracket = name.find('[').filter(|_| !read.ends_with('"'));
    let name = match bracket {
        Some(bracket) => {
            let after_name = read.len() - name.len() + bracket;
            *input = &start[after_name..];
            name[..bracket].to_owned()
        }
        None => name,
    };
    let range = opt(port_range).parse_next(input)?;
    Ok((array, PortSlice { name, range }))
}

pub(crate) fn chain(input: &mut &str) -> ModalResult<Chain> {
    let (array, from) = preceded((CHAIN, space1), array_ports).parse_next(input)?;
    (space0, symbol("->"), space0).parse_next(input)?;
    let right_side = *input;
    let (other, to) = array_ports.parse_next(input)?;
    if other != array {
        return fail_at(
            input,
            right_side,
            "the array from before the `->`, because a chain joins the copies of one array",
        );
    }
    if to.port_count() != from.port_count() {
        return fail_at(
            input,
            right_side,
            "as many ports as there are before the `->`",
        );
    }
    Ok(Chain {
        array,
        from,
        to,
        comment: None,
        span: None,
    })
}

pub(crate) fn reserve(input: &mut &str) -> ModalResult<ReserveKind> {
    let tile = || identifier.map(str::to_owned);
    let except = preceded((space1, word("except"), space0), cut_err(one_or_list(name)));
    let region = (
        terminated(tile(), ".."),
        cut_err(tile().context(expected("a tile after the `..`"))),
        opt(except),
    )
        .map(|(from, to, except)| ReserveKind::Region {
            from,
            to,
            except: except.unwrap_or_default(),
        });
    let wire = (terminated(tile(), '/'), cut_err(name))
        .map(|(tile, wire)| ReserveKind::Wire(WireName { tile, wire }));
    let site = site_name.map(ReserveKind::Site);
    preceded((RESERVE, space1), alt((region, wire, site))).parse_next(input)
}

/// The name of a design and its part.
pub(crate) fn design_line(input: &mut &str) -> ModalResult<(String, String)> {
    preceded(
        (symbol("design"), space1),
        (design_name, preceded((space0, word("for"), space0), string)),
    )
    .parse_next(input)
}
