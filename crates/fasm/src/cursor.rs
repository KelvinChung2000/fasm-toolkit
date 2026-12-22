use crate::design::{Hop, Link, RouteStart, Step};
use crate::design_parser::{
    CHAIN, INCLUDE, LUT, MACRO, PLACE, RESERVE, SETTING, constant, dotted_name, instance_statement,
    link, lone_constant, name, reserved, route_start, states, step, string, through_word,
};
use crate::parser::{annotation_name, decimal, feature_name, identifier, is_word, value};
use std::iter;
use std::ops::Range;
use winnow::ascii::{space0, space1};
use winnow::combinator::{alt, delimited, eof, fail, opt, peek, preceded, repeat, terminated};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{none_of, one_of, take_till, take_while};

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

/// What a part of a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Keyword,
    Comment,
    /// A path, a prefix, the name of a design or a part, or the value of an annotation.
    String,
    Number,
    Operator,
    Instance,
    Net,
    Macro,
    Copy,
    Port,
    SiteType,
    Site,
    Tile,
    Wire,
    Pin,
    Setting,
    SettingOption,
    Lut,
    LutOutput,
    LutInput,
    /// `gnd` or `vcc`.
    Constant,
    Annotation,
    /// The name of a plain FASM feature.
    Feature,
}

/// A part of a line and its place in it. A quoted name has its quotes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub role: Role,
    pub bytes: Range<usize>,
}

/// A quoted name. If it has no end yet, it goes to the end of the line.
fn quoted<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    let part = alt((
        take_till(1.., ['"', '\\', '\n', '\r']).void(),
        ('\\', opt(none_of(['\n', '\r']))).void(),
    ));
    ('"', repeat::<_, _, (), _, _>(0.., part), opt('"'))
        .take()
        .parse_next(input)
}

fn number<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    alt((value.take().map(str::trim_ascii_end), decimal)).parse_next(input)
}

/// The first word of a statement and what makes the tokens of the rest.
type Statement<'s> = (&'static str, fn(&mut Tokenizer<'s>));

struct Tokenizer<'s> {
    text: &'s str,
    rest: &'s str,
    tokens: Vec<Token>,
}

impl<'s> Tokenizer<'s> {
    fn next(&self) -> &'s str {
        self.rest.trim_start_matches([' ', '\t'])
    }

    fn is_next<T>(&self, mut part: impl ModalParser<&'s str, T, ContextError>) -> bool {
        part.parse_next(&mut self.next()).is_ok()
    }

    /// Steps over `part` if it is next.
    fn skip<T>(&mut self, mut part: impl ModalParser<&'s str, T, ContextError>) -> bool {
        let mut rest = self.next();
        let is_next = part.parse_next(&mut rest).is_ok();
        if is_next {
            self.rest = rest;
        }
        is_next
    }

    /// Makes a token of `part` if it is next. The parser gives the text from its start.
    fn take(
        &mut self,
        role: Role,
        mut part: impl ModalParser<&'s str, &'s str, ContextError>,
    ) -> bool {
        let start = self.text.len() - self.next().len();
        let mut end = start;
        let is_next = self.skip(|input: &mut &'s str| {
            end += part.parse_next(input)?.len();
            Ok(())
        });
        if is_next {
            let bytes = start..end;
            self.tokens.push(Token { role, bytes });
        }
        is_next
    }

    fn statement(&mut self) {
        let statements: [Statement<'s>; 15] = [
            ("fasmpp", |line| {
                line.take(Role::Number, decimal);
            }),
            ("design", |line| {
                line.take(Role::String, quoted);
                line.take(Role::Keyword, "part");
                line.take(Role::String, quoted);
            }),
            (INCLUDE, |line| {
                line.take(Role::String, quoted);
                line.take(Role::Keyword, reserved("as"));
                line.take(Role::String, quoted);
            }),
            ("inst", |line| {
                line.take(Role::Instance, quoted);
                line.take(Role::SiteType, identifier);
                line.take(Role::Keyword, "at");
                line.take(Role::Site, feature_name);
            }),
            ("net", Self::net),
            (MACRO, |line| {
                line.take(Role::Macro, quoted);
                line.take(Role::Keyword, "anchor");
                line.take(Role::Instance, quoted);
            }),
            (PLACE, |line| {
                line.take(Role::Macro, quoted);
                line.take(Role::Keyword, "as");
                line.take(Role::Copy, quoted);
                line.take(Role::Keyword, "at");
                line.list(Role::Site);
                line.take(Role::Keyword, reserved("fixed"));
            }),
            (CHAIN, |line| {
                line.take(Role::Copy, quoted);
                line.port_slice();
                line.take(Role::Operator, "->");
                line.port_slice();
            }),
            (RESERVE, Self::reserve),
            (SETTING, |line| {
                line.take(Role::Setting, feature_name);
                line.take(Role::Operator, "=");
                let _ = line.take(Role::SettingOption, alt((quoted, identifier)))
                    || line.take(Role::Number, number);
                line.annotations();
            }),
            (LUT, |line| {
                line.take(Role::Lut, identifier);
                line.take(Role::LutOutput, identifier);
                line.take(Role::Operator, "=");
                line.function();
                line.annotations();
            }),
            ("outpin", Self::pin),
            ("inpin", Self::pin),
            ("pip", |line| {
                line.take(Role::Tile, identifier);
                line.take(Role::Wire, identifier);
                line.take(Role::Operator, "->");
                line.take(Role::Wire, identifier);
            }),
            ("route", Self::route),
        ];
        for (keyword, parts) in statements {
            if states(self.next(), keyword) {
                self.take(Role::Keyword, keyword);
                return parts(self);
            }
        }
        self.feature();
    }

    fn pin(&mut self) {
        self.take(Role::Instance, quoted);
        self.take(Role::Pin, identifier);
    }

    fn net(&mut self) {
        self.take(Role::Net, quoted);
        self.take(Role::Constant, constant.take());
        if self.take(Role::Keyword, reserved("port")) {
            self.take(Role::Port, quoted);
            self.take(Role::Keyword, "at");
            self.stop(false);
        }
        self.take(Role::Keyword, reserved("fixed"));
    }

    /// A pin, a port or a wire. The first wire of a route needs its tile, so a name alone is a
    /// tile until then. Tells whether a wire is known now.
    fn stop(&mut self, after_wire: bool) -> bool {
        if self.is_next('"') {
            self.pin();
            return after_wire;
        }
        if self.is_next((reserved("port"), space0, '"')) {
            self.take(Role::Keyword, "port");
            self.take(Role::Copy, quoted);
            self.take(Role::Port, quoted);
            return after_wire;
        }
        if !after_wire || self.is_next((identifier, space0, identifier)) {
            self.take(Role::Tile, identifier);
        }
        self.take(Role::Wire, identifier) || after_wire
    }

    fn route(&mut self) {
        let mut after_wire = !self.take(Role::Constant, lone_constant.take()) && self.stop(false);
        while self.take(Role::Operator, link.take()) {
            if self.take(Role::Keyword, through_word) {
                self.take(Role::Site, feature_name);
                self.take(Role::Pin, identifier);
                self.take(Role::Pin, identifier);
            } else {
                after_wire = self.stop(after_wire);
            }
        }
    }

    fn list(&mut self, role: Role) {
        while self.take(role, feature_name) && self.skip(',') {}
    }

    fn port_slice(&mut self) {
        self.take(Role::Port, identifier);
        self.address();
    }

    fn reserve(&mut self) {
        if self.is_next((identifier, space1, "to", space1, identifier)) {
            self.take(Role::Tile, identifier);
            self.take(Role::Keyword, "to");
            self.take(Role::Tile, identifier);
            if self.take(Role::Keyword, reserved("except")) {
                self.list(Role::Wire);
            }
        } else if self.is_next((identifier, space1, identifier)) {
            self.take(Role::Tile, identifier);
            self.take(Role::Wire, identifier);
        } else {
            self.take(Role::Site, feature_name);
        }
    }

    fn function(&mut self) {
        while self.take(Role::Operator, one_of(['~', '&', '^', '|']).take())
            || self.take(Role::LutInput, identifier)
            || self.take(Role::Number, decimal)
            || self.skip(one_of(['(', ')']))
        {}
    }

    fn address(&mut self) {
        if self.skip('[') {
            self.take(Role::Number, decimal);
            if self.skip(':') {
                self.take(Role::Number, decimal);
            }
            self.skip(']');
        }
    }

    fn annotations(&mut self) {
        if !self.skip('{') {
            return;
        }
        while self.take(Role::Annotation, annotation_name) {
            self.take(Role::Operator, "=");
            self.take(Role::String, quoted);
            self.skip(',');
        }
        self.skip('}');
    }

    fn feature(&mut self) {
        self.take(Role::Feature, feature_name);
        self.address();
        if self.take(Role::Operator, "=") {
            self.take(Role::Number, number);
        }
        self.annotations();
    }

    /// Steps over the part that is not understood. A `#` in quotes does not start a comment.
    fn comment(&mut self) {
        let code = alt((quoted, take_till(1.., ['"', '#'])));
        self.skip(repeat::<_, _, (), _, _>(0.., code));
        self.take(Role::Comment, ('#', take_till(0.., ['\n', '\r'])).take());
    }
}

/// The parts of `line` with their roles, in the order of the text. Punctuation and a part that is
/// not understood have no token, so the line can be one that is not finished.
pub fn tokens(line: &str) -> Vec<Token> {
    let mut tokenizer = Tokenizer {
        text: line,
        rest: line,
        tokens: Vec::new(),
    };
    tokenizer.statement();
    tokenizer.comment();
    tokenizer.tokens
}
