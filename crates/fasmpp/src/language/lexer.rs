use super::cursor::is_reserved;
use crate::design::Link;
use fasm::grammar::{is_word, value};
use std::ops::Range;
use winnow::Parser;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TokenKind {
    /// From a `#` to the end of the line.
    Comment,
    Str,
    /// A number, or a FASM value such as `4'b1010`.
    Number,
    /// A name, with its backticks if it has them.
    Name,
    /// A reserved word.
    Keyword,
    Link(Link),
    /// An operator, a bracket or another character.
    Mark,
    LineEnd,
}

/// A part of the text of a program. Only spaces are between two of them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub kind: TokenKind,
    pub start: usize,
    pub end: usize,
}

impl Token {
    pub fn bytes(&self) -> Range<usize> {
        self.start..self.end
    }
}

/// The part of `rest` up to the next `quote`, or up to the end of the line if there is none.
fn quoted(rest: &str, quote: char) -> usize {
    let mut is_escaped = false;
    for (at, character) in rest.char_indices().skip(1) {
        match character {
            '\n' | '\r' => return at,
            _ if is_escaped => is_escaped = false,
            '\\' if quote == '"' => is_escaped = true,
            _ if character == quote => return at + quote.len_utf8(),
            _ => {}
        }
    }
    rest.len()
}

fn number(rest: &str) -> usize {
    match value.take().parse_peek(rest) {
        Ok((_, read)) => read.trim_ascii_end().len(),
        Err(_) => rest
            .bytes()
            .position(|byte| !byte.is_ascii_digit())
            .unwrap_or(rest.len())
            .max(1),
    }
}

fn next(rest: &str) -> (TokenKind, usize) {
    let bytes = rest.as_bytes();
    match bytes {
        [b'\n', ..] => (TokenKind::LineEnd, 1),
        [b'\r', b'\n', ..] => (TokenKind::LineEnd, 2),
        [b'#', ..] => {
            let end = rest.find(['\n', '\r']);
            (TokenKind::Comment, end.unwrap_or(rest.len()))
        }
        [b'"', ..] => (TokenKind::Str, quoted(rest, '"')),
        [b'`', ..] => (TokenKind::Name, quoted(rest, '`')),
        [b'0'..=b'9' | b'\'', ..] => (TokenKind::Number, number(rest)),
        [b'-', b'>', ..] => (TokenKind::Link(Link::Path), 2),
        [b'~', b'>', ..] => (TokenKind::Link(Link::Gap), 2),
        [b'.', b'.', ..] | [b'~', b'+', ..] | [b'=' | b'!' | b'<' | b'>', b'=', ..] => {
            (TokenKind::Mark, 2)
        }
        [first, ..] if is_word((*first).into()) => {
            let end = bytes.iter().position(|byte| !is_word((*byte).into()));
            let word = &rest[..end.unwrap_or(rest.len())];
            match is_reserved(word) {
                true => (TokenKind::Keyword, word.len()),
                false => (TokenKind::Name, word.len()),
            }
        }
        _ => {
            let length = rest.chars().next().map_or(0, char::len_utf8);
            (TokenKind::Mark, length)
        }
    }
}

/// The tokens of a program. The text can have faults, because each token stands for itself.
pub fn tokens(text: &str) -> impl Iterator<Item = Token> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let rest = text[at..].trim_start_matches([' ', '\t']);
        if rest.is_empty() {
            return None;
        }
        let start = text.len() - rest.len();
        let (kind, length) = next(rest);
        at = start + length;
        Some(Token {
            kind,
            start,
            end: at,
        })
    })
}
