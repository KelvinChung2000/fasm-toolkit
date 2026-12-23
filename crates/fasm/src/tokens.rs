use crate::design::Version;
use crate::design_parser::{
    InstanceLineKind, instance_line_kind, reserved, states, string, v1_constant,
};
use crate::grammar::{
    CHAIN, EVERY_COPY, IMPORT, INPIN, INSTANCE, MACRO, NET, OUTPIN, PIP, PORT, RESERVE, constant,
    link, plain,
};
use crate::parser::{annotation_name, decimal, feature_name, identifier, value};
use std::ops::Range;
use winnow::combinator::{alt, opt, repeat};
use winnow::error::ContextError;
use winnow::prelude::*;
use winnow::token::{none_of, one_of, take_till};

/// What a part of a line is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    Keyword,
    Comment,
    /// A path, a prefix, the name of a design or a part, or the value of an annotation.
    String,
    Number,
    Operator,
    /// An instance, or a copy of a macro.
    Instance,
    Net,
    Macro,
    /// The name that a macro gives to one of its ports.
    Port,
    /// The site type or the macro of an instance.
    Kind,
    Site,
    /// The site, the instance or the copy where the steps of an instance start.
    Start,
    Tile,
    Wire,
    /// A pin of an instance or of a site, or a port of a copy.
    Pin,
    Setting,
    SettingOption,
    Lut,
    LutOutput,
    LutInput,
    /// `1'b0` or `1'b1`, or `gnd` or `vcc` in version 1.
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

/// The name that a token with `text` stands for.
pub fn unquoted(text: &str) -> String {
    string.parse(text).unwrap_or_else(|_| text.to_owned())
}

/// What the items of a list are.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum List {
    Sites,
    Ends,
    Wires,
}

/// Finds the parts of the lines of a file, one line after the other.
#[derive(Debug, Clone)]
pub struct Tokenizer {
    version: Version,
    /// The list that goes on in the next line.
    list: Option<List>,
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

fn chosen_name<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    alt((quoted, plain)).parse_next(input)
}

fn number<'s>(input: &mut &'s str) -> ModalResult<&'s str> {
    alt((value.take().map(str::trim_ascii_end), decimal)).parse_next(input)
}

impl Tokenizer {
    /// For lines of `version`, up to a `fasmpp` line with another one.
    pub fn new(version: Version) -> Self {
        Self {
            version,
            list: None,
        }
    }

    /// Whether the last line ends inside a list.
    pub fn is_in_list(&self) -> bool {
        self.list.is_some()
    }

    /// The parts of `line` with their roles, in the order of the text. Punctuation and a part that
    /// is not understood have no token, so the line can be one that is not finished.
    pub fn line(&mut self, line: &str) -> Vec<Token> {
        let mut reader = Reader {
            text: line,
            rest: line,
            tokens: Vec::new(),
            list: self.list,
        };
        if states(reader.next(), "fasmpp") {
            reader.keyword("fasmpp");
            let version = reader.next();
            reader.take(Role::Number, decimal);
            self.version = match version.starts_with('2') {
                true => Version::V2,
                false => Version::V1,
            };
        } else if self.version == Version::V1 {
            reader.statement_of_version_1();
        } else if let Some(list) = self.list {
            reader.items(list);
            reader.end_of_statement();
        } else {
            reader.statement();
        }
        self.list = reader.list;
        reader.comment();
        reader.tokens
    }
}

/// The first word of a statement and what makes the tokens of the rest.
type Statement<'s> = (&'static str, fn(&mut Reader<'s>));

struct Reader<'s> {
    text: &'s str,
    rest: &'s str,
    tokens: Vec<Token>,
    list: Option<List>,
}

impl<'s> Reader<'s> {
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
            self.push(role, start..end);
        }
        is_next
    }

    fn push(&mut self, role: Role, bytes: Range<usize>) {
        self.tokens.push(Token { role, bytes });
    }

    fn keyword(&mut self, word: &'static str) -> bool {
        self.take(Role::Keyword, reserved(word))
    }

    fn statement(&mut self) {
        let statements: [Statement<'s>; 11] = [
            ("design", |line| {
                line.take(Role::String, chosen_name);
                line.keyword("for");
                line.take(Role::String, quoted);
            }),
            (IMPORT, |line| {
                line.take(Role::String, quoted);
                line.keyword("as");
                line.take(Role::String, chosen_name);
            }),
            (INSTANCE, Self::instance),
            (NET, |line| {
                line.take(Role::Net, chosen_name);
                line.take(Role::Operator, "=");
                line.path();
            }),
            (PORT, |line| {
                line.take(Role::Port, chosen_name);
                line.take(Role::Operator, "=");
                line.path();
                if line.keyword("as") {
                    line.take(Role::Net, chosen_name);
                }
                line.take(Role::Constant, constant.take());
            }),
            (MACRO, |line| {
                line.take(Role::Macro, chosen_name);
                if line.skip('<') {
                    line.take(Role::Instance, chosen_name);
                }
            }),
            (CHAIN, |line| {
                line.ports();
                line.take(Role::Operator, "->");
                line.ports();
            }),
            (RESERVE, Self::reserve),
            (OUTPIN, |line| {
                line.reference();
            }),
            (INPIN, |line| {
                line.reference();
            }),
            (PIP, |line| {
                line.reference();
                line.take(Role::Operator, "->");
                line.take(Role::Wire, identifier);
            }),
        ];
        for (keyword, parts) in statements {
            if states(self.next(), keyword) {
                self.take(Role::Keyword, keyword);
                return parts(self);
            }
        }
        match instance_line_kind(self.next()) {
            InstanceLineKind::Setting => self.setting(),
            InstanceLineKind::Equation => self.equation(),
            InstanceLineKind::Fasm if self.is_path() => self.path(),
            InstanceLineKind::Fasm => self.feature(),
        }
    }

    /// Whether the line is a path of a net. A path has an arrow after its start.
    fn is_path(&self) -> bool {
        let mut ahead = Reader {
            text: self.text,
            rest: self.rest,
            tokens: Vec::new(),
            list: None,
        };
        ahead.end();
        self.is_next('"') || ahead.is_next(link)
    }

    fn instance(&mut self) {
        self.take(Role::Instance, chosen_name);
        self.take(Role::Operator, "=");
        self.take(Role::Kind, chosen_name);
        let has_steps = self.skip('<');
        if has_steps {
            if self.take(Role::Number, decimal) {
                self.skip(',');
            }
            self.take(Role::Keyword, identifier);
            self.skip(':');
            self.take(Role::Number, decimal);
            self.skip('>');
        }
        if self.skip('(') {
            if self.skip('[') {
                self.items(List::Sites);
            } else if has_steps {
                self.take(Role::Start, chosen_name);
            } else {
                self.take(Role::Site, feature_name);
            }
        }
        self.end_of_statement();
    }

    /// What follows a list on its last line.
    fn end_of_statement(&mut self) {
        self.skip(')');
    }

    /// The items of a list up to its `]`, or up to the end of the line if it goes on.
    fn items(&mut self, list: List) {
        self.list = Some(list);
        loop {
            match list {
                List::Sites => self.take(Role::Site, feature_name),
                List::Ends => self.reference(),
                List::Wires => self.take(Role::Wire, identifier),
            };
            if self.skip(']') {
                self.list = None;
                return;
            }
            if !self.skip(',') {
                self.list = self.list.filter(|_| self.next().is_empty());
                return;
            }
        }
    }

    /// A pin, a port or a wire. Returns false if none is next.
    fn reference(&mut self) -> bool {
        let start = self.text.len() - self.next().len();
        let Ok(owner) = chosen_name.parse_next(&mut self.next()) else {
            return false;
        };
        self.skip(chosen_name);
        let is_every_copy = self.rest.starts_with(EVERY_COPY);
        self.rest = self.rest.strip_prefix(EVERY_COPY).unwrap_or(self.rest);
        let end = start + owner.len();
        if owner.starts_with('"') || is_every_copy {
            self.push(Role::Instance, start..end);
            if self.rest.starts_with('.') {
                self.rest = &self.rest[1..];
                self.take_here(Role::Pin);
            }
            return true;
        }
        let Some(split) = owner.rfind(['.', '/']) else {
            self.push(Role::Wire, start..end);
            return true;
        };
        let (before, after) = match owner[split..].starts_with('.') {
            true => (Role::Instance, Role::Pin),
            false => (Role::Tile, Role::Wire),
        };
        self.push(before, start..start + split);
        if split + 1 < owner.len() {
            self.push(after, start + split + 1..end);
        } else {
            self.take_here(after);
        }
        true
    }

    /// Takes a name that starts right here.
    fn take_here(&mut self, role: Role) {
        if !self.rest.starts_with([' ', '\t']) {
            self.take(role, chosen_name);
        }
    }

    /// One end of a hop, which can be a path through a site or a list.
    fn end(&mut self) {
        if self.take(Role::Constant, constant.take()) {
            return;
        }
        if self.skip('[') {
            return self.items(List::Ends);
        }
        if self.is_next((feature_name, '(')) {
            self.take(Role::Site, feature_name);
            self.skip('(');
            self.take(Role::Pin, identifier);
            self.take(Role::Operator, "->");
            self.take(Role::Pin, identifier);
            self.skip(')');
            return;
        }
        self.reference();
    }

    fn path(&mut self) {
        self.end();
        while self.list.is_none() && self.take(Role::Operator, link.take()) {
            self.end();
        }
    }

    fn ports(&mut self) {
        self.reference();
        self.address();
    }

    fn reserve(&mut self) {
        if self.is_next((identifier, "..")) {
            self.take(Role::Tile, identifier);
            self.take(Role::Operator, "..");
            self.take(Role::Tile, identifier);
            if self.keyword("except") {
                match self.skip('[') {
                    true => self.items(List::Wires),
                    false => {
                        self.take(Role::Wire, identifier);
                    }
                }
            }
        } else if self.is_next((identifier, '/')) {
            self.reference();
        } else {
            self.take(Role::Site, feature_name);
        }
    }

    fn setting(&mut self) {
        self.take(Role::Setting, feature_name);
        self.skip(':');
        let _ = self.take(Role::SettingOption, alt((quoted, identifier)))
            || self.take(Role::Number, number);
        self.annotations();
    }

    /// An equation, or a plain FASM feature with a value.
    fn equation(&mut self) {
        let is_feature = self.is_next((
            feature_name,
            repeat::<_, _, (), _, _>(0.., one_of([' ', '\t'])),
            '=',
            repeat::<_, _, (), _, _>(0.., one_of([' ', '\t'])),
            alt((constant.value(false), number.value(true))).verify(|is_number| *is_number),
        ));
        if is_feature || !self.is_next((identifier, '.', identifier)) {
            return self.feature();
        }
        self.take(Role::Lut, identifier);
        self.skip('.');
        self.take(Role::LutOutput, identifier);
        self.take(Role::Operator, "=");
        while self.take(Role::Operator, one_of(['~', '&', '^', '|']).take())
            || self.take(Role::LutInput, identifier)
            || self.take(Role::Constant, constant.take())
            || self.skip(one_of(['(', ')']))
        {}
        self.annotations();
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

    fn statement_of_version_1(&mut self) {
        let pin = |line: &mut Self| {
            line.take(Role::Instance, quoted);
            line.take(Role::Pin, identifier);
        };
        let statements: [Statement<'s>; 6] = [
            ("design", |line| {
                line.take(Role::String, quoted);
                line.keyword("part");
                line.take(Role::String, quoted);
            }),
            (INSTANCE, |line| {
                line.take(Role::Instance, quoted);
                line.take(Role::Kind, identifier);
                line.keyword("at");
                line.take(Role::Site, feature_name);
            }),
            (NET, |line| {
                line.take(Role::Net, quoted);
                line.take(Role::Constant, v1_constant.take());
            }),
            (OUTPIN, pin),
            (INPIN, pin),
            (PIP, |line| {
                line.take(Role::Tile, identifier);
                line.take(Role::Wire, identifier);
                line.take(Role::Operator, "->");
                line.take(Role::Wire, identifier);
            }),
        ];
        for (keyword, parts) in statements {
            if states(self.next(), keyword) {
                self.take(Role::Keyword, keyword);
                return parts(self);
            }
        }
        self.feature();
    }
}
