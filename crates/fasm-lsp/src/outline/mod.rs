//! The names and the blocks of a program of version 2, as its text alone tells them.
//!
//! The text can have faults, so this does not use the parser. The evaluator knows the values.

mod statements;
mod values;

use fasm::Link;
use fasm::language::{Token, TokenKind};
use fasm_device::Device;
use statements::Reader;
use std::ops::Range;

/// What a part of a text is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role {
    Keyword,
    Comment,
    String,
    Number,
    Operator,
    Link,
    Gap,
    Type,
    Macro,
    Function,
    Library,
    Parameter,
    Variable,
    Cell,
    Net,
    Instance,
    File,
    /// A name of an instance, a group or an imported file.
    Member,
    Tile,
    Bel,
    Wire,
    Pin,
    Setting,
    /// The option of a setting, or the input of a LUT.
    Option,
    Annotation,
    Feature,
}

fn role_of(link: Link) -> Role {
    match link {
        Link::Path => Role::Link,
        Link::Gap => Role::Gap,
    }
}

/// What can follow a value.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Shape {
    Loc,
    Bel,
    Macro,
    Instance,
    Other,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Word {
    start: u32,
    end: u32,
    pub(crate) role: Role,
    /// The place in [`Outline::definitions`] of the name that the word is.
    definition: Option<u32>,
}

impl Word {
    pub(crate) fn new(bytes: Range<usize>, role: Role) -> Self {
        let offset = |byte| u32::try_from(byte).expect("an open text has at most `u32::MAX` bytes");
        Self {
            start: offset(bytes.start),
            end: offset(bytes.end),
            role,
            definition: None,
        }
    }

    pub(crate) fn bytes(&self) -> Range<usize> {
        self.start as usize..self.end as usize
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Definition {
    pub(crate) name: String,
    pub(crate) role: Role,
    pub(crate) bytes: Range<usize>,
    /// The text that tells what the name is, such as the signature of a macro.
    pub(crate) statement: Range<usize>,
    shape: Shape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockKind {
    File,
    Macro,
    Function,
    For,
    If,
    /// The entries for the Bel that this part of the text names.
    Config(Range<usize>),
}

/// The Bel whose entries the last of `blocks` has, past each `for` and `if`.
fn configured<'b>(
    blocks: impl DoubleEndedIterator<Item = &'b BlockKind>,
) -> Option<&'b Range<usize>> {
    let mut inner = blocks.rev();
    match inner.find(|kind| !matches!(kind, BlockKind::For | BlockKind::If)) {
        Some(BlockKind::Config(bel)) => Some(bel),
        _ => None,
    }
}

/// The words of a text, in its order, and the names that it defines.
pub(crate) struct Outline {
    pub(crate) words: Vec<Word>,
    pub(crate) definitions: Vec<Definition>,
    /// The blocks that are open at the end of the text.
    pub(crate) blocks: Vec<BlockKind>,
    /// The names that a statement at the end of the text can use.
    pub(crate) visible: Vec<usize>,
    /// Where the last statement starts, if it is not finished.
    pub(crate) open_statement: Option<usize>,
    pub(crate) tokens: Vec<Token>,
}

impl Outline {
    pub(crate) fn of(text: &str, device: Option<&Device>) -> Self {
        Self::up_to(text, text.len(), device)
    }

    /// The outline of the text before `end`. A macro or a function can be below that.
    pub(crate) fn up_to(text: &str, end: usize, device: Option<&Device>) -> Self {
        Reader::new(text, end, device).read()
    }

    /// The word at `byte`, or the one that ends there.
    pub(crate) fn word_at(&self, byte: usize) -> Option<(usize, &Word)> {
        let count = self
            .words
            .partition_point(|word| word.bytes().start <= byte);
        let last = count.checked_sub(1)?;
        let word = &self.words[last];
        (byte <= word.bytes().end).then_some((last, word))
    }

    pub(crate) fn definition_of(&self, word: &Word) -> Option<&Definition> {
        word.definition
            .map(|index| &self.definitions[index as usize])
    }

    /// The Bel that a statement at the end of the text configures.
    pub(crate) fn configured(&self) -> Option<&Range<usize>> {
        configured(self.blocks.iter())
    }

    pub(crate) fn find(&self, name: &str) -> Option<&Definition> {
        let mut visible = self.visible.iter().map(|&index| &self.definitions[index]);
        visible.find(|definition| definition.name == name)
    }
}

/// The value that ends with the last of `tokens`, such as `s[i - 1].q`.
pub(crate) fn last_value(text: &str, tokens: &[Token]) -> Option<Range<usize>> {
    let is = |token: &Token, marks: &[&str]| marks.contains(&&text[token.bytes()]);
    let end = tokens.last()?.end;
    let mut first = tokens.len() - 1;
    loop {
        let mut depth = 0_usize;
        while is(&tokens[first], &[")", "]", ">"]) || depth > 0 {
            if is(&tokens[first], &[")", "]", ">"]) {
                depth += 1;
            } else if is(&tokens[first], &["(", "[", "<"]) {
                depth -= 1;
            }
            let has_owner = first > 0 && tokens[first - 1].end == tokens[first].start;
            if depth == 0 && !has_owner {
                return Some(tokens[first].start..end);
            }
            first = first.checked_sub(1)?;
        }
        if tokens[first].kind != TokenKind::Name {
            return None;
        }
        let has_owner = first > 1 && is(&tokens[first - 1], &[".", "/"]);
        if !has_owner {
            return Some(tokens[first].start..end);
        }
        first -= 2;
    }
}

/// A name without its backticks.
pub(crate) fn plain(name: &str) -> &str {
    name.trim_matches('`')
}
