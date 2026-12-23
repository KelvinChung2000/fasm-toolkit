//! What a statement that is not finished needs at the place of the cursor.

use crate::design::{Hop, Link, Place, RouteStart, Step, Version};
use crate::design_parser::{name, reserved, setting_name, string, v1_instance_line};
use crate::grammar::{
    CHAIN, EVERY_COPY, INPIN, INSTANCE, NET, OUTPIN, PIP, PORT, RESERVE, design_name,
    instance_line, link, plain, route_start, step,
};
use crate::parser::is_word;
use winnow::ascii::{digit1, multispace0, space0, space1};
use winnow::combinator::{alt, delimited, eof, fail, opt, peek, preceded, repeat, terminated};
use winnow::prelude::*;
use winnow::token::{take_till, take_while};

/// What a statement needs next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// A site for an instance of `kind`, which is a site type or a macro.
    Site {
        kind: String,
    },
    /// The direction of the steps of an instance.
    Direction,
    /// The name of a setting.
    Setting,
    SettingValue {
        setting: String,
    },
    /// The name of a pin or a port.
    Pin {
        instance: String,
    },
    /// The name of a wire.
    Wire {
        tile: String,
    },
    /// A step after a `->`.
    Step {
        start: RouteStart,
        hops: Vec<Hop>,
    },
}

fn is_name_part(character: char) -> bool {
    is_word(character) || character == '.'
}

fn part_of_name(input: &mut &str) -> ModalResult<()> {
    (take_while(0.., is_name_part), eof)
        .void()
        .parse_next(input)
}

fn part_of_value(input: &mut &str) -> ModalResult<()> {
    (take_till(0.., ['#', '{']), eof).void().parse_next(input)
}

fn part_of_step(input: &mut &str) -> ModalResult<()> {
    (take_till(0.., ['#', '>']), eof).void().parse_next(input)
}

/// What is after `[` and the finished items of a list.
fn in_list<T>(item: fn(&mut &str) -> ModalResult<T>) -> impl FnMut(&mut &str) -> ModalResult<()> {
    move |input| {
        let finished = (item, multispace0, ',', multispace0);
        let parser = ('[', multispace0, repeat::<_, _, (), _, _>(0.., finished));
        parser.void().parse_next(input)
    }
}

fn site_name(input: &mut &str) -> ModalResult<()> {
    take_while(1.., is_name_part).void().parse_next(input)
}

fn direction(input: &mut &str) -> ModalResult<Wanted> {
    let count = (digit1, space0, ',', space0);
    ('<', space0, opt(count))
        .value(Wanted::Direction)
        .parse_next(input)
}

fn instance(input: &mut &str) -> ModalResult<Wanted> {
    let equals = (space0, '=', space0);
    let kind = preceded((INSTANCE, space1, design_name, equals), design_name).parse_next(input)?;
    spaces(input)?;
    let start = *input;
    if let Ok(wanted) = terminated(direction, peek(part_of_name)).parse_next(input) {
        return Ok(wanted);
    }
    *input = start;
    let steps = ('<', take_till(1.., ['>', '(', '\n']), '>', space0);
    (opt(steps), '(', space0, opt(in_list(site_name))).parse_next(input)?;
    Ok(Wanted::Site { kind })
}

fn spaces(input: &mut &str) -> ModalResult<()> {
    space0.void().parse_next(input)
}

fn part_of_plain(input: &mut &str) -> ModalResult<()> {
    let is_part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '$' | '[' | ']' | '"');
    (take_while(0.., is_part), eof).void().parse_next(input)
}

/// `INSTANCE.PIN` or `TILE/WIRE`, of which the last name is not finished.
fn part_of_reference(input: &mut &str) -> ModalResult<Wanted> {
    let start = *input;
    if let Some(instance) = opt(quoted_or_array).parse_next(input)? {
        return Ok(Wanted::Pin { instance });
    }
    let owner = plain.parse_next(input)?;
    let is_last = |c| matches!(c, '.' | '/');
    let Some((before, last)) = owner.rsplit_once(is_last) else {
        return fail.parse_next(input);
    };
    let is_wire = owner[before.len()..].starts_with('/');
    *input = &start[owner.len() - last.len()..];
    let name = before.to_owned();
    Ok(match is_wire {
        true => Wanted::Wire { tile: name },
        false => Wanted::Pin { instance: name },
    })
}

/// The instance before a `.`, if the text tells where its name ends.
fn quoted_or_array(input: &mut &str) -> ModalResult<String> {
    let quoted = terminated(string, opt(EVERY_COPY));
    let array = terminated(plain, EVERY_COPY).map(str::to_owned);
    terminated(alt((quoted, array)), '.').parse_next(input)
}

fn end_of_path(input: &mut &str) -> ModalResult<()> {
    let pin = opt((opt(EVERY_COPY), '.', design_name));
    (design_name, pin).void().parse_next(input)
}

fn reference_in_list(input: &mut &str) -> ModalResult<Wanted> {
    preceded(opt(in_list(end_of_path)), part_of_reference).parse_next(input)
}

fn path(input: &mut &str) -> ModalResult<Wanted> {
    let before_start = *input;
    let start = match terminated(route_start, peek((space0, link))).parse_next(input) {
        Ok(start) => start,
        Err(_) => {
            *input = before_start;
            return part_of_reference(input);
        }
    };
    let mut is_after_wire = matches!(start, RouteStart::Wire(_));
    let mut hops = Vec::new();
    loop {
        let link = delimited(space0, link, space0).parse_next(input)?;
        let after_link = *input;
        let finished = step(input, is_after_wire);
        let Ok(finished) = finished.and_then(|step| {
            peek((space0, self::link)).parse_next(input)?;
            Ok(step)
        }) else {
            *input = after_link;
            return match link {
                Link::Path if !input.starts_with('[') => Ok(Wanted::Step { start, hops }),
                Link::Path | Link::Gap => reference_in_list(input),
            };
        };
        is_after_wire |= matches!(finished, Step::Wire { .. });
        hops.push(Hop {
            link,
            step: finished,
        });
    }
}

/// Finds what a net, a chain or a reservation needs. A path has the statement for itself.
fn reference(input: &mut &str) -> ModalResult<Wanted> {
    let named = (
        alt((reserved(NET), reserved(PORT))),
        space1,
        design_name,
        (space0, '=', space0),
    );
    let chained = (
        reserved(CHAIN),
        space1,
        opt((take_till(1.., ['>', '\n']), '>', space0)),
    );
    let single = (
        alt((
            reserved(OUTPIN),
            reserved(INPIN),
            reserved(PIP),
            reserved(RESERVE),
        )),
        space1,
    );
    if opt(alt((chained.void(), single.void())))
        .parse_next(input)?
        .is_some()
    {
        return part_of_reference(input);
    }
    opt(named).parse_next(input)?;
    path(input)
}

fn in_instance(input: &mut &str) -> ModalResult<Wanted> {
    let value = delimited(space0, setting_name, (space0, ':', space0));
    let value = value.map(|setting| Wanted::SettingValue { setting });
    let setting = space0.value(Wanted::Setting);
    alt((
        terminated(value, peek(part_of_value)),
        terminated(setting, peek(part_of_name)),
    ))
    .parse_next(input)
}

fn in_design(input: &mut &str) -> ModalResult<Wanted> {
    spaces(input)?;
    if input.starts_with(|c| !is_name_part(c) && c != '"' && c != '$') {
        return fail.parse_next(input);
    }
    alt((
        terminated(instance, peek(part_of_name)),
        terminated(reference, peek(alt((part_of_plain, part_of_step)))),
    ))
    .parse_next(input)
}

fn in_version_1(input: &mut &str) -> ModalResult<Wanted> {
    let site = delimited(
        (INSTANCE, space1, string, space0),
        name,
        (space0, reserved("at"), space1),
    );
    let pin = delimited(
        (alt((reserved(OUTPIN), reserved(INPIN))), space0),
        string,
        space1,
    );
    let wanted = alt((
        site.map(|kind| Wanted::Site { kind }),
        pin.map(|instance| Wanted::Pin { instance }),
    ));
    delimited(space0, wanted, peek(part_of_name)).parse_next(input)
}

/// What a statement needs at the end of `text`, which starts at the start of the statement. The
/// number is the place in `text` of the part that is already there. A line in the block of an
/// instance states something else than the same line elsewhere.
///
/// `None` if nothing known is wanted there, or if the text before it has a fault.
pub fn wanted(text: &str, version: Version, is_in_instance: bool) -> Option<(Wanted, usize)> {
    let mut rest = text;
    let wanted = match (version, is_in_instance) {
        (Version::V1, true) => return None,
        (Version::V1, false) => in_version_1(&mut rest),
        (Version::V2, true) => in_instance(&mut rest),
        (Version::V2, false) => in_design(&mut rest),
    };
    Some((wanted.ok()?, text.len() - rest.len()))
}

/// The place of the start of the statement that has `byte`. A list goes on in the next line after
/// a `[` or a `,`.
pub fn statement_start(text: &str, byte: usize) -> usize {
    let start_of_line = |end: usize| text[..end].rfind('\n').map_or(0, |line_end| line_end + 1);
    let mut start = start_of_line(byte);
    while start > 0 {
        let before = start_of_line(start - 1);
        if !text[before..start].trim_end().ends_with(['[', ',']) {
            break;
        }
        start = before;
    }
    start
}

/// The place of the instance whose block starts at the end of `line`.
pub fn opened_instance(line: &str, version: Version) -> Option<Place> {
    let mut rest = line;
    match version {
        Version::V1 => {
            let opened = preceded(space0, v1_instance_line).parse_next(&mut rest);
            let (_, _, site) = opened.ok()?;
            Some(Place::Site(site))
        }
        Version::V2 => {
            let opened = preceded(space0, instance_line).parse_next(&mut rest).ok()?;
            opened.is_open.then_some(opened.place)
        }
    }
}
