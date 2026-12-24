use super::statements::Reader;
use super::{Definition, Role, Shape, plain, role_of};
use fasmpp::language::{Token, TokenKind};
use fasmpp_elaborate::{LIBRARY, LibraryFunction};

/// What an expression has.
#[derive(Default)]
pub(super) struct Facts {
    pub(super) is_path: bool,
    /// What the only value of the expression is.
    pub(super) shape: Option<Shape>,
}

/// The part of an expression between two brackets, or all of it.
struct Level {
    close: Option<&'static str>,
    /// What the value before the next token is.
    shape: Option<Shape>,
    has_wire: bool,
}

impl Reader<'_> {
    /// Reads an expression or a path up to a token that cannot belong to it. `has_options`
    /// tells that an unknown name is an option of a setting or an input of a LUT.
    pub(super) fn expression(&mut self, has_options: bool) -> Facts {
        let mut facts = Facts::default();
        let mut is_single = true;
        let mut levels = vec![Level {
            close: None,
            shape: None,
            has_wire: false,
        }];
        while let Some(token) = self.peek() {
            let count = levels.len();
            let level = levels.last_mut().expect("an expression has a level");
            match token.kind {
                TokenKind::LineEnd if count > 1 && !self.is_at_statement(self.at + 1) => {
                    self.at += 1;
                }
                TokenKind::Comment if count > 1 => self.push(Role::Comment),
                TokenKind::LineEnd | TokenKind::Comment => break,
                TokenKind::Str | TokenKind::Number => {
                    level.shape = Some(Shape::Other);
                    self.push(match token.kind {
                        TokenKind::Str => Role::String,
                        _ => Role::Number,
                    });
                }
                TokenKind::Keyword => match self.text_of(token) {
                    "true" | "false" => {
                        level.shape = Some(Shape::Other);
                        self.push(Role::Keyword);
                    }
                    _ => break,
                },
                TokenKind::Link(link) => {
                    level.shape = None;
                    facts.is_path |= levels.iter().all(|level| level.close != Some(")"));
                    self.push(role_of(link));
                }
                TokenKind::Name => {
                    let (role, shape, definition) = self.start_of_value(token, level, has_options);
                    level.has_wire |= role == Role::Wire;
                    level.shape = Some(shape);
                    self.push_name(role, definition);
                }
                TokenKind::Mark => match self.text_of(token) {
                    "." | "/" if level.shape.is_some() => self.part(token, level),
                    open @ ("(" | "[" | "<") => {
                        let is_after_name = self.at > 0 && {
                            let last = self.tokens[self.at - 1];
                            last.kind == TokenKind::Name && last.end == token.start
                        };
                        if open == "<" && !is_after_name {
                            level.shape = None;
                            is_single = false;
                            self.push(Role::Operator);
                            continue;
                        }
                        let has_wire = level.has_wire;
                        self.at += 1;
                        levels.push(Level {
                            close: Some(match open {
                                "(" => ")",
                                "[" => "]",
                                _ => ">",
                            }),
                            shape: None,
                            has_wire,
                        });
                    }
                    close if level.close == Some(close) => {
                        self.at += 1;
                        levels.pop();
                        let level = levels.last_mut().expect("the outer level has no bracket");
                        level.shape = Some(match (close, level.shape) {
                            (")", Some(Shape::Macro)) => Shape::Instance,
                            (_, shape) => shape.unwrap_or(Shape::Other),
                        });
                    }
                    "," if count > 1 => {
                        level.shape = None;
                        self.at += 1;
                    }
                    ":" if level.close == Some("]") => self.at += 1,
                    "=" | "{" | "}" | ")" | "]" | "," | ":" => break,
                    "&" | "|" | "^" | "~" | "+" | "~+" | "-" | "*" | ".." | "==" | "!=" | "<="
                    | ">=" | ">" => {
                        level.shape = None;
                        is_single &= count > 1;
                        self.push(Role::Operator);
                    }
                    _ => self.at += 1,
                },
            }
        }
        facts.shape = levels[0].shape.filter(|_| is_single);
        facts
    }

    /// The `.NAME` or `/NAME` after a value.
    fn part(&mut self, mark: Token, level: &mut Level) {
        self.at += 1;
        let is_wire = self.text_of(mark) == "/";
        let name = self.peek().filter(|token| token.kind == TokenKind::Name);
        if name.is_none() {
            level.shape = None;
            return;
        }
        let is_called = self.is_at(self.at + 1, "(") || self.is_at(self.at + 1, "<");
        let (role, shape) = match level.shape {
            _ if is_wire => (Role::Wire, Shape::Other),
            Some(Shape::Loc) => (Role::Bel, Shape::Bel),
            Some(Shape::Bel) => (Role::Pin, Shape::Other),
            _ if is_called => (Role::Macro, Shape::Macro),
            _ => (Role::Member, Shape::Other),
        };
        level.has_wire |= is_wire;
        level.shape = Some(shape);
        self.push(role);
    }

    /// The meaning of a name that nothing is before.
    fn start_of_value(
        &self,
        token: Token,
        level: &Level,
        has_options: bool,
    ) -> (Role, Shape, Option<usize>) {
        let name = plain(self.text_of(token));
        if let Some(index) = self.lookup(name) {
            let Definition { role, shape, .. } = self.definitions[index];
            return (role, shape, Some(index));
        }
        let is_followed_by = |text| self.is_at(self.at + 1, text);
        let has_parts = [".", "/", "(", "<"].into_iter().any(is_followed_by);
        let (role, shape) = if has_options && !has_parts {
            (Role::Option, Shape::Other)
        } else if LIBRARY
            .iter()
            .any(|function: &LibraryFunction| function.name == name)
        {
            let shape = match name {
                "loc" => Shape::Loc,
                "bel" => Shape::Bel,
                _ => Shape::Other,
            };
            (Role::Library, shape)
        } else if let Some(device) = self.device {
            match (device.tile(name), device.site(name)) {
                (Ok(_), _) => (Role::Tile, Shape::Loc),
                (_, Ok(_)) => (Role::Bel, Shape::Bel),
                _ if level.has_wire => (Role::Wire, Shape::Other),
                _ if is_followed_by("(") || is_followed_by("<") => (Role::Macro, Shape::Macro),
                _ => (Role::Variable, Shape::Other),
            }
        } else if is_followed_by(".") || is_followed_by("/") {
            (Role::Tile, Shape::Loc)
        } else if level.has_wire {
            (Role::Wire, Shape::Other)
        } else if is_followed_by("(") || is_followed_by("<") {
            (Role::Macro, Shape::Macro)
        } else if is_followed_by("{") {
            (Role::Bel, Shape::Bel)
        } else {
            (Role::Variable, Shape::Other)
        };
        (role, shape, None)
    }
}
