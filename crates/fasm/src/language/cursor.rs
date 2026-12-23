use super::tree::{Comment, Located, Margin, Name, TextRange};
use crate::error::{ParseError, ValidationError};
use crate::parser::{is_word, syntax_error, unexpected};
use std::fmt::Display;
use std::mem;
use winnow::ModalResult;

const MOST_LEVELS: usize = 256;

const LEVELS: &str = "at most 256 levels of brackets. Move a part to a macro, a function or a name";

/// The fault is in a box, so the result of a step in deep brackets needs little of the stack.
pub(super) type Parsed<T> = Result<T, Box<ParseError>>;

/// A word that a name needs backticks for.
pub(super) fn is_reserved(word: &str) -> bool {
    matches!(
        word,
        "import"
            | "as"
            | "macro"
            | "fn"
            | "for"
            | "in"
            | "if"
            | "else"
            | "return"
            | "true"
            | "false"
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Position {
    offset: usize,
    line: u32,
}

/// The rules between the brackets around the position.
#[derive(Debug, Clone, Copy)]
pub(super) struct Mode {
    pub newlines_are_free: bool,
    /// Whether `<` and `>` compare. If not, they are brackets.
    pub angles_compare: bool,
}

impl Mode {
    pub const LINES: Self = Self {
        newlines_are_free: false,
        angles_compare: true,
    };
    pub const BRACKETS: Self = Self {
        newlines_are_free: true,
        angles_compare: true,
    };
}

/// A position in the text of a file. The parser moves it from one token to the next.
#[derive(Debug, Clone)]
pub(super) struct Cursor<'s> {
    text: &'s str,
    position: Position,
    mode: Mode,
    levels: usize,
}

impl<'s> Cursor<'s> {
    pub fn new(text: &'s str) -> Self {
        Self {
            text,
            position: Position { offset: 0, line: 1 },
            mode: Mode::LINES,
            levels: 0,
        }
    }

    pub fn position(&self) -> Position {
        self.position
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn rest(&self) -> &'s str {
        &self.text[self.position.offset..]
    }

    /// The text from the next token on.
    pub fn ahead(&self) -> &'s [u8] {
        &self.text.as_bytes()[self.next_token().offset..]
    }

    fn next_token(&self) -> Position {
        let bytes = self.text.as_bytes();
        let Position {
            mut offset,
            mut line,
        } = self.position;
        loop {
            match bytes.get(offset) {
                Some(b' ' | b'\t') => offset += 1,
                Some(b'\n') if self.mode.newlines_are_free => {
                    offset += 1;
                    line += 1;
                }
                Some(b'\r')
                    if self.mode.newlines_are_free && bytes.get(offset + 1) == Some(&b'\n') =>
                {
                    offset += 1;
                }
                _ => return Position { offset, line },
            }
        }
    }

    /// Moves to the next token.
    pub fn skip(&mut self) {
        self.position = self.next_token();
    }

    fn skip_spaces(&mut self) {
        let rest = self.rest().trim_start_matches([' ', '\t']);
        self.position.offset = self.text.len() - rest.len();
    }

    pub fn is_at_end(&self) -> bool {
        self.position.offset == self.text.len()
    }

    pub fn is_at(&self, token: &str) -> bool {
        self.rest().starts_with(token)
    }

    pub fn is_next(&self, token: &str) -> bool {
        self.ahead().starts_with(token.as_bytes())
    }

    /// Moves to the next token and past it if it is `token`.
    pub fn eat(&mut self, token: &str) -> bool {
        let is_next = self.is_next(token);
        if is_next {
            self.skip();
            self.position.offset += token.len();
        }
        is_next
    }

    pub fn expect(&mut self, token: &str, expected: impl Display) -> Parsed<()> {
        if self.eat(token) {
            return Ok(());
        }
        Err(self.fault_ahead(expected))
    }

    /// The word at the position, or an empty text.
    pub fn word(&self) -> &'s str {
        let rest = self.rest();
        let length = (rest.bytes())
            .position(|byte| !is_word(byte.into()))
            .unwrap_or(rest.len());
        match rest.as_bytes().first() {
            Some(byte) if !byte.is_ascii_digit() => &rest[..length],
            _ => "",
        }
    }

    pub fn eat_word(&mut self, word: &str) -> bool {
        let mut ahead = self.clone();
        ahead.skip();
        let is_next = ahead.word() == word;
        if is_next {
            ahead.position.offset += word.len();
            *self = ahead;
        }
        is_next
    }

    pub fn expect_word(&mut self, word: &str) -> Parsed<()> {
        if self.eat_word(word) {
            return Ok(());
        }
        Err(self.fault_ahead(format_args!("`{word}`")))
    }

    pub fn name(&mut self) -> Parsed<Located<Name>> {
        self.skip();
        let start = self.position;
        let text = if self.is_at("`") {
            self.position.offset += 1;
            let rest = self.rest();
            let text = &rest[..rest.find(['`', '\n', '\r']).unwrap_or(rest.len())];
            self.position.offset += text.len();
            if text.is_empty() {
                return Err(self.fault("a name between the backticks"));
            }
            self.expect("`", "a backtick at the end of the name")?;
            text
        } else {
            let word = self.word();
            if word.is_empty() {
                return Err(self.fault("a name"));
            }
            if is_reserved(word) {
                return Err(self.fault(format_args!(
                    "a name. `{word}` is a reserved word, so put it in backticks"
                )));
            }
            self.position.offset += word.len();
            word
        };
        Ok(self.located(start, Name::from_token(text)))
    }

    /// The part of a token that `parser` reads. It can read spaces after it.
    pub fn read<T>(&mut self, mut parser: impl FnMut(&mut &'s str) -> ModalResult<T>) -> Parsed<T> {
        let start = self.rest();
        let mut rest = start;
        let value = parser(&mut rest)
            .map_err(|error| Box::new(syntax_error(self.line_start(), rest, self.line(), error)))?;
        let read = &start[..start.len() - rest.len()];
        self.position.offset += read.trim_end_matches([' ', '\t']).len();
        Ok(value)
    }

    /// The decimal digits at the position, with their `_`.
    pub fn digits(&self) -> &'s str {
        let rest = self.rest();
        let is_digit = |byte: u8| byte.is_ascii_digit() || byte == b'_';
        let length = rest.bytes().position(|byte| !is_digit(byte));
        match rest.as_bytes().first() {
            Some(b'0'..=b'9') => &rest[..length.unwrap_or(rest.len())],
            _ => "",
        }
    }

    pub fn advance(&mut self, length: usize) {
        self.position.offset += length;
    }

    pub fn enter(&mut self, mode: Mode) -> Parsed<Mode> {
        if self.levels == MOST_LEVELS {
            return Err(self.fault(LEVELS));
        }
        self.levels += 1;
        Ok(mem::replace(&mut self.mode, mode))
    }

    pub fn leave(&mut self, outer: Mode) {
        self.levels -= 1;
        self.mode = outer;
    }

    fn eat_newline(&mut self) -> bool {
        let length = match self.rest().as_bytes() {
            [b'\n', ..] | [b'\r'] => 1,
            [b'\r', b'\n', ..] => 2,
            _ => return false,
        };
        self.position.offset += length;
        self.position.line += 1;
        true
    }

    fn comment(&mut self) -> Option<Comment> {
        let start = self.position;
        let text = self.rest().strip_prefix('#')?;
        let text = &text[..text.find(['\n', '\r']).unwrap_or(text.len())];
        self.position.offset += 1 + text.len();
        Some(self.located(start, text.into()))
    }

    /// The comment on the rest of the line. Moves to the next line if there is only a comment.
    pub fn end_of_line(&mut self) -> Option<Comment> {
        self.skip_spaces();
        let comment = self.comment();
        self.eat_newline();
        comment
    }

    /// The comment after a statement, which ends with its line or before a `}`.
    pub fn end_of_statement(&mut self) -> Parsed<Option<Comment>> {
        self.skip_spaces();
        let comment = self.comment();
        let is_end = self.eat_newline() || self.is_at_end() || self.is_at("}");
        match is_end {
            true => Ok(comment),
            false => Err(self.fault("the end of the line")),
        }
    }

    pub fn is_at_statement_end(&self) -> bool {
        matches!(
            self.ahead(),
            [] | [b'\n' | b'#' | b'}', ..] | [b'\r'] | [b'\r', b'\n', ..]
        )
    }

    /// The blank lines and the comments from the start of a line to the next item. `is_first`
    /// leaves out the blank lines at the start.
    pub fn margin(&mut self, is_first: bool) -> Vec<Margin> {
        let mut lines = Vec::new();
        let mut is_blank = false;
        loop {
            self.skip_spaces();
            let comment = self.comment();
            let is_line = self.eat_newline();
            if comment.is_none() && is_line {
                is_blank = true;
                continue;
            }
            if is_blank && !(is_first && lines.is_empty()) {
                lines.push(Margin::Blank);
            }
            is_blank = false;
            match comment {
                Some(comment) => lines.push(Margin::Comment(comment)),
                None => return lines,
            }
        }
    }

    pub fn range_from(&self, start: Position) -> TextRange {
        let offset = |offset| u32::try_from(offset).expect("the text has at most `u32::MAX` bytes");
        TextRange {
            line: start.line,
            start: offset(start.offset),
            end: offset(self.position.offset),
        }
    }

    pub fn located<T>(&self, start: Position, value: T) -> Located<T> {
        Located {
            value,
            range: self.range_from(start),
        }
    }

    fn line(&self) -> usize {
        self.position.line as usize
    }

    /// The text from the start of the current line on.
    fn line_start(&self) -> &'s str {
        let read = &self.text[..self.position.offset];
        &self.text[read.rfind('\n').map_or(0, |end| end + 1)..]
    }

    /// The fault that the text has something else than `expected` at the position.
    #[cold]
    pub fn fault(&self, expected: impl Display) -> Box<ParseError> {
        let expected = expected.to_string();
        let (start, rest) = (self.line_start(), self.rest());
        Box::new(unexpected(start, rest, self.line(), expected))
    }

    /// The fault that the next token is something else than `expected`.
    #[cold]
    pub fn fault_ahead(&self, expected: impl Display) -> Box<ParseError> {
        let mut ahead = self.clone();
        ahead.skip();
        ahead.fault(expected)
    }

    #[cold]
    pub fn invalid(&self, error: ValidationError) -> Box<ParseError> {
        let line = self.line();
        Box::new(ParseError::Invalid { line, error })
    }
}
