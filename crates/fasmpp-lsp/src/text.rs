use ls_types::{Position, PositionEncodingKind, TextDocumentContentChangeEvent};
use std::iter;
use std::ops::Range;
use std::sync::Arc;

/// What a column counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Encoding {
    Utf8,
    Utf16,
}

impl Encoding {
    pub(crate) fn kind(self) -> PositionEncodingKind {
        match self {
            Self::Utf8 => PositionEncodingKind::UTF8,
            Self::Utf16 => PositionEncodingKind::UTF16,
        }
    }

    fn width(self, character: char) -> usize {
        match self {
            Self::Utf8 => character.len_utf8(),
            Self::Utf16 => character.len_utf16(),
        }
    }

    pub(crate) fn length(self, text: &str) -> usize {
        match self {
            Self::Utf8 => text.len(),
            Self::Utf16 => text.encode_utf16().count(),
        }
    }
}

#[derive(Debug, Clone)]
struct Content {
    text: String,
    /// The first byte of each line.
    starts: Vec<usize>,
}

/// A text whose only line end is `\n`. A clone is the same text and costs nothing.
#[derive(Debug, Clone)]
pub(crate) struct Text(Arc<Content>);

impl AsRef<str> for Text {
    fn as_ref(&self) -> &str {
        &self.0.text
    }
}

fn starts_after(text: &str, from: usize) -> impl Iterator<Item = usize> {
    text.match_indices('\n').map(move |(at, _)| from + at + 1)
}

impl Text {
    pub(crate) fn new(text: String) -> Self {
        let text = fasmpp::with_line_feeds(text);
        let starts = iter::once(0).chain(starts_after(&text, 0)).collect();
        Self(Arc::new(Content { text, starts }))
    }

    /// Whether `other` is a clone of this one.
    pub(crate) fn is(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    pub(crate) fn len(&self) -> usize {
        self.0.text.len()
    }

    /// The bytes of the line at `index`, which counts from zero, without its `\n`. After the
    /// last line, an empty range at the end.
    pub(crate) fn line(&self, index: usize) -> Range<usize> {
        let end = match self.0.starts.get(index + 1) {
            Some(next) => next - 1,
            None => self.len(),
        };
        self.0.starts.get(index).copied().unwrap_or(end)..end
    }

    pub(crate) fn line_of(&self, byte: usize) -> usize {
        self.0.starts.partition_point(|start| *start <= byte) - 1
    }

    pub(crate) fn position(&self, byte: usize, encoding: Encoding) -> Position {
        let line = self.line_of(byte);
        let before = &self.as_ref()[self.0.starts[line]..byte];
        Position::new(line as u32, encoding.length(before) as u32)
    }

    pub(crate) fn range(&self, bytes: &Range<usize>, encoding: Encoding) -> ls_types::Range {
        ls_types::Range::new(
            self.position(bytes.start, encoding),
            self.position(bytes.end, encoding),
        )
    }

    /// The byte at `position`. A column after the end of its line is the end, as the protocol
    /// has it.
    pub(crate) fn byte(&self, position: Position, encoding: Encoding) -> usize {
        let line = self.line(position.line as usize);
        let mut left = position.character as usize;
        for (at, character) in self.as_ref()[line.clone()].char_indices() {
            let width = encoding.width(character);
            if left < width {
                return line.start + at;
            }
            left -= width;
        }
        line.end
    }

    /// Makes `change`. A clone of the text before it stays as it is.
    pub(crate) fn apply(&mut self, change: TextDocumentContentChangeEvent, encoding: Encoding) {
        let Some(range) = change.range else {
            *self = Self::new(change.text);
            return;
        };
        let start = self.byte(range.start, encoding);
        let bytes = start..self.byte(range.end, encoding).max(start);
        let new = fasmpp::with_line_feeds(change.text);
        let first = self.line_of(bytes.start) + 1;
        let last = self.line_of(bytes.end) + 1;
        let Content { text, starts } = Arc::make_mut(&mut self.0);
        for start in &mut starts[last..] {
            *start = *start - bytes.len() + new.len();
        }
        starts.splice(first..last, starts_after(&new, bytes.start));
        text.replace_range(bytes, &new);
    }
}

fn common_start(left: &[u8], right: &[u8]) -> usize {
    const BLOCK: usize = 4096;
    let blocks = iter::zip(left.as_chunks::<BLOCK>().0, right.as_chunks::<BLOCK>().0);
    let same = BLOCK * blocks.take_while(|(left, right)| left == right).count();
    let rest = iter::zip(&left[same..], &right[same..]);
    same + rest.take_while(|(left, right)| left == right).count()
}

fn common_end(left: &[u8], right: &[u8]) -> usize {
    const BLOCK: usize = 4096;
    let blocks = iter::zip(
        left.as_rchunks::<BLOCK>().1.iter().rev(),
        right.as_rchunks::<BLOCK>().1.iter().rev(),
    );
    let same = BLOCK * blocks.take_while(|(left, right)| left == right).count();
    let left = left[..left.len() - same].iter().rev();
    let right = right[..right.len() - same].iter().rev();
    same + iter::zip(left, right)
        .take_while(|(left, right)| left == right)
        .count()
}

/// The one part of a text that another text has in a different form.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Difference {
    pub(crate) old: Range<usize>,
    pub(crate) new: Range<usize>,
}

impl Difference {
    /// Both parts start and end between two characters.
    pub(crate) fn between(old: &str, new: &str) -> Self {
        let mut start = common_start(old.as_bytes(), new.as_bytes());
        while !old.is_char_boundary(start) || !new.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = common_end(&old.as_bytes()[start..], &new.as_bytes()[start..]);
        while !old.is_char_boundary(old.len() - end) || !new.is_char_boundary(new.len() - end) {
            end -= 1;
        }
        Self {
            old: start..old.len() - end,
            new: start..new.len() - end,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.old.is_empty() && self.new.is_empty()
    }

    /// The byte of the old text at `byte` of the new one, unless it is inside the new part.
    pub(crate) fn to_old(&self, byte: usize) -> Option<usize> {
        if byte <= self.new.start {
            Some(byte)
        } else if byte >= self.new.end {
            Some(byte - self.new.end + self.old.end)
        } else {
            None
        }
    }

    /// The byte of the new text at `byte` of the old one. A byte in the old part goes to the
    /// start of the new one.
    pub(crate) fn to_new(&self, byte: usize) -> usize {
        if byte >= self.old.end {
            byte - self.old.end + self.new.end
        } else {
            byte.min(self.new.start)
        }
    }
}

#[cfg(test)]
#[path = "../../../tests/rust/lsp/text.rs"]
mod tests;
