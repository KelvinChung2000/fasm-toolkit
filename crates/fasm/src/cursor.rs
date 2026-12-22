use crate::design::{Hop, Link, RouteStart, Step};
use crate::design_parser::{
    PLACE, SETTING, constant, dotted_name, instance_statement, link, name, reserved, route_start,
    step, string,
};
use crate::parser::is_word;
use std::iter;
use std::ops::Range;
use winnow::ascii::{space0, space1};
use winnow::combinator::{alt, delimited, eof, fail, opt, peek, preceded, repeat, terminated};
use winnow::prelude::*;
use winnow::token::{take_till, take_while};

/// What a statement needs next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Wanted {
    /// A site for an instance.
    Site {
        site_type: String,
    },
    /// A site for a copy of a macro.
    CopySite {
        macro_name: String,
    },
    /// The name of a setting.
    Setting,
    SettingValue {
        setting: String,
    },
    /// The name of a pin.
    Pin {
        instance: String,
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

fn site(input: &mut &str) -> ModalResult<Wanted> {
    delimited(
        ("inst", space1, string, space0),
        name,
        (space0, reserved("at"), space1),
    )
    .map(|site_type| Wanted::Site { site_type })
    .parse_next(input)
}

fn copy_site(input: &mut &str) -> ModalResult<Wanted> {
    let other_site = (take_while(1.., is_name_part), space0, ',', space0);
    let copy = (space0, reserved("as"), space0, string, space0);
    delimited(
        (PLACE, space1),
        string,
        (
            copy,
            (reserved("at"), space1),
            repeat::<_, _, (), _, _>(0.., other_site),
        ),
    )
    .map(|macro_name| Wanted::CopySite { macro_name })
    .parse_next(input)
}

fn setting(input: &mut &str) -> ModalResult<Wanted> {
    (reserved(SETTING), space1)
        .value(Wanted::Setting)
        .parse_next(input)
}

fn setting_value(input: &mut &str) -> ModalResult<Wanted> {
    delimited(
        (reserved(SETTING), space1),
        dotted_name("a setting name"),
        (space0, '=', space0),
    )
    .map(|setting| Wanted::SettingValue { setting })
    .parse_next(input)
}

fn instance(input: &mut &str) -> ModalResult<Wanted> {
    terminated(string, space1)
        .map(|instance| Wanted::Pin { instance })
        .parse_next(input)
}

fn pin(input: &mut &str) -> ModalResult<Wanted> {
    let keyword = alt((reserved("outpin"), reserved("inpin"), reserved("route")));
    let port = (reserved("port"), space0, string, space0, reserved("at"));
    let net = ("net", space1, string, space0, opt(constant), space0, port);
    preceded((alt((keyword.void(), net.void())), space0), instance).parse_next(input)
}

fn route(input: &mut &str) -> ModalResult<Wanted> {
    let start = preceded((reserved("route"), space0), route_start).parse_next(input)?;
    let mut after_wire = matches!(start, RouteStart::Wire(_));
    let mut hops = Vec::new();
    loop {
        let arrow = delimited(space0, link, space0).parse_next(input)?;
        let after_arrow = *input;
        let finished = terminated(step(after_wire), peek((space0, link))).parse_next(input);
        let Ok(finished) = finished else {
            *input = after_arrow;
            return match arrow {
                Link::Path => Ok(Wanted::Step { start, hops }),
                Link::Gap => instance(input),
            };
        };
        after_wire |= matches!(finished, Step::Wire { .. });
        hops.push(Hop {
            link: arrow,
            step: finished,
        });
    }
}

/// What a statement needs at the end of `text`, which starts at the start of its line. The number
/// is the place in `text` of the part that is already there.
///
/// `None` if a name is not wanted there, or if the text before it has a fault.
pub fn wanted(text: &str) -> Option<(Wanted, usize)> {
    let of_name = alt((site, copy_site, setting, pin));
    let statement = alt((
        terminated(of_name, peek(part_of_name)),
        terminated(setting_value, peek(part_of_value)),
        terminated(route, peek(part_of_step)),
        fail,
    ));
    let mut rest = text;
    let wanted = preceded(space0, statement).parse_next(&mut rest).ok()?;
    Some((wanted, text.len() - rest.len()))
}

/// The place of each name and each keyword in `statement`, in the order of the text. A quoted
/// name has its quotes. The statement is one that the parser takes, and a comment has no names.
pub fn names(statement: &str) -> impl Iterator<Item = Range<usize>> {
    let mut rest = statement;
    iter::from_fn(move || {
        let is_start = |c: char| c == '"' || c == '#' || c.is_ascii_alphabetic();
        let found = preceded(
            take_till(0.., is_start),
            alt((string.take(), take_while(1.., is_name_part))),
        )
        .parse_next(&mut rest)
        .ok()?;
        let end = statement.len() - rest.len();
        Some(end - found.len()..end)
    })
}

/// The site type and the site of the instance that `line` opens, if it does.
pub fn opened_instance(line: &str) -> Option<(String, String)> {
    let opened = preceded(space0, instance_statement).parse_peek(line);
    let (_, (_, site_type, site)) = opened.ok()?;
    Some((site_type, site))
}
