//! What the server knows about version 1 and plain FASM, whose statements each have one line.

use crate::outline::{Role, Word};
use fasm::Link;
use fasm::language::{Token, TokenKind, tokens};
use fasm_device::{Device, SiteId};
use std::ops::Range;

/// The words of `text`. A line that is not finished has the words that are there.
pub(crate) fn words(text: &str) -> Vec<Word> {
    let mut words = Vec::new();
    let tokens: Vec<_> = tokens(text).collect();
    for line in tokens.split(|token| token.kind == TokenKind::LineEnd) {
        Line { text, rest: line }.words(&mut words);
    }
    words
}

/// The tokens of one line that have no word yet.
struct Line<'t> {
    text: &'t str,
    rest: &'t [Token],
}

impl Line<'_> {
    fn is_next(&self, text: &str) -> bool {
        self.rest
            .first()
            .is_some_and(|token| self.text[token.bytes()] == *text)
    }

    fn take(&mut self, words: &mut Vec<Word>, role: Role, kind: TokenKind) -> bool {
        let next = self.rest.first().filter(|token| token.kind == kind);
        if let Some(token) = next {
            words.push(Word::new(token.bytes(), role));
            self.rest = &self.rest[1..];
        }
        next.is_some()
    }

    fn keyword(&mut self, words: &mut Vec<Word>, word: &str) -> bool {
        let is_next = self.is_next(word);
        if is_next {
            words.push(Word::new(self.rest[0].bytes(), Role::Keyword));
            self.rest = &self.rest[1..];
        }
        is_next
    }

    /// `NAME.NAME` as one word.
    fn dotted(&mut self, words: &mut Vec<Word>, role: Role) {
        let is_part =
            |token: &&Token| token.kind == TokenKind::Name || self.text[token.bytes()] == *".";
        let count = self.rest.iter().take_while(is_part).count();
        if let [first, ..] = self.rest[..count] {
            words.push(Word::new(first.start..self.rest[count - 1].end, role));
            self.rest = &self.rest[count..];
        }
    }

    fn words(mut self, words: &mut Vec<Word>) {
        let is_quoted = (self.rest.get(1)).is_some_and(|token| token.kind == TokenKind::Str);
        let is_pin = (self.rest.get(1)).is_some_and(|token| token.kind == TokenKind::Name);
        if self.is_next("fasmpp") {
            self.keyword(words, "fasmpp");
        } else if is_quoted && self.keyword(words, "design") {
            self.take(words, Role::String, TokenKind::Str);
            self.keyword(words, "part");
            self.take(words, Role::String, TokenKind::Str);
        } else if is_quoted && self.keyword(words, "inst") {
            self.take(words, Role::String, TokenKind::Str);
            self.take(words, Role::Type, TokenKind::Name);
            self.keyword(words, "at");
            self.dotted(words, Role::Bel);
        } else if is_quoted && self.keyword(words, "net") {
            self.take(words, Role::String, TokenKind::Str);
            self.take(words, Role::Option, TokenKind::Name);
        } else if is_quoted && (self.keyword(words, "outpin") || self.keyword(words, "inpin")) {
            self.take(words, Role::String, TokenKind::Str);
            self.take(words, Role::Pin, TokenKind::Name);
        } else if is_pin && self.keyword(words, "pip") {
            self.take(words, Role::Tile, TokenKind::Name);
            self.take(words, Role::Wire, TokenKind::Name);
            self.take(words, Role::Link, TokenKind::Link(Link::Path));
            self.take(words, Role::Wire, TokenKind::Name);
        } else {
            self.dotted(words, Role::Feature);
        }
        while let Some(token) = self.rest.first() {
            let role = match token.kind {
                TokenKind::Comment => Role::Comment,
                TokenKind::Str => Role::String,
                TokenKind::Number => Role::Number,
                TokenKind::Name | TokenKind::Keyword => Role::Annotation,
                TokenKind::Mark if self.is_next("=") => Role::Operator,
                TokenKind::Mark | TokenKind::Link(_) | TokenKind::LineEnd => {
                    self.rest = &self.rest[1..];
                    continue;
                }
            };
            words.push(Word::new(token.bytes(), role));
            self.rest = &self.rest[1..];
        }
    }
}

/// What a place needs, with the bytes that are already there.
pub(crate) enum Wanted {
    /// A site of this type.
    Site(String),
    PinOf(SiteId),
}

pub(crate) enum Found {
    Site(SiteId),
    /// The tile, the source and the destination.
    Pip([String; 3]),
}

/// The text of a file and its words.
pub(crate) struct Lines<'t> {
    text: &'t str,
    words: Vec<Word>,
}

impl<'t> Lines<'t> {
    pub(crate) fn new(text: &'t str) -> Self {
        let words = words(text);
        Self { text, words }
    }

    fn text_of(&self, word: &Word) -> &'t str {
        &self.text[word.bytes()]
    }

    /// The words of the line that has `byte`, up to `end`.
    fn line(&self, byte: usize, end: usize) -> &[Word] {
        let start = self.text[..byte].rfind('\n').map_or(0, |end| end + 1);
        let first = self
            .words
            .partition_point(|word| word.bytes().start < start);
        let last = self.words.partition_point(|word| word.bytes().end <= end);
        &self.words[first..last.max(first)]
    }

    fn whole_line(&self, byte: usize) -> &[Word] {
        let end = self.text[byte..]
            .find('\n')
            .map_or(self.text.len(), |end| byte + end);
        self.line(byte, end)
    }

    /// The place in the words of the name of the instance `quoted`.
    fn instance(&self, quoted: &str) -> Option<usize> {
        let mut pairs = self.words.windows(2);
        let inst = pairs
            .position(|pair| self.text_of(&pair[0]) == "inst" && self.text_of(&pair[1]) == quoted);
        inst.map(|inst| inst + 1)
    }

    /// Where the instance at `byte` is defined.
    pub(crate) fn definition(&self, byte: usize) -> Option<Range<usize>> {
        let line = self.whole_line(byte);
        let keyword = self.text_of(line.first()?);
        let name = line
            .get(1)
            .filter(|_| matches!(keyword, "inst" | "outpin" | "inpin"))?;
        let is_there = name.bytes().start <= byte && byte <= name.bytes().end;
        let place = self.instance(self.text_of(name)).filter(|_| is_there)?;
        Some(self.words[place].bytes())
    }

    /// What the device has at `byte`, and the bytes of its name.
    pub(crate) fn found(&self, device: &Device, byte: usize) -> Option<(Found, Range<usize>)> {
        let line = self.whole_line(byte);
        if let [pip, tile, source, _, destination] = line
            && self.text_of(pip) == "pip"
        {
            let names = [tile, source, destination].map(|word| self.text_of(word).to_owned());
            return Some((
                Found::Pip(names),
                pip.bytes().start..destination.bytes().end,
            ));
        }
        let has_byte = |word: &&Word| word.bytes().start <= byte && byte <= word.bytes().end;
        let site = line.iter().find(has_byte)?;
        let found = device
            .site(self.text_of(site))
            .ok()
            .filter(|_| site.role == Role::Bel)?;
        Some((Found::Site(found), site.bytes()))
    }

    /// What is wanted at `byte`, where a part of a name can be.
    pub(crate) fn wanted(&self, device: &Device, byte: usize) -> Option<(Wanted, Range<usize>)> {
        let is_part = |c: char| c.is_ascii_alphanumeric() || matches!(c, '_' | '.');
        let start = self.text[..byte].trim_end_matches(is_part).len();
        let wanted = match self.line(start, start) {
            [inst, _, kind, at] if [self.text_of(inst), self.text_of(at)] == ["inst", "at"] => {
                Wanted::Site(self.text_of(kind).to_owned())
            }
            [pin, name] if matches!(self.text_of(pin), "outpin" | "inpin") => {
                let place = self.instance(self.text_of(name))?;
                let site = self.words[place..]
                    .iter()
                    .find(|word| word.role == Role::Bel)?;
                Wanted::PinOf(device.site(self.text_of(site)).ok()?)
            }
            _ => return None,
        };
        Some((wanted, start..byte))
    }
}
