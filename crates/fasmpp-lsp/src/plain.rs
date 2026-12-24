use crate::outline::{Role, Word};
use fasmpp::language::{Token, TokenKind, tokens};

/// The words of `text`, which is FASM. A line that is not finished has the words that are there.
pub(crate) fn words(text: &str) -> Vec<Word> {
    let tokens: Vec<_> = tokens(text).collect();
    (tokens.split(|token| token.kind == TokenKind::LineEnd))
        .flat_map(|line| words_of_line(text, line))
        .collect()
}

/// The feature is one word with all its dots.
fn words_of_line(text: &str, line: &[Token]) -> impl Iterator<Item = Word> {
    let is_part = |token: &&Token| token.kind == TokenKind::Name || text[token.bytes()] == *".";
    let (feature, rest) = line.split_at(line.iter().take_while(is_part).count());
    let feature = (feature.first().zip(feature.last()))
        .map(|(first, last)| Word::new(first.start..last.end, Role::Feature));
    let others = rest.iter().filter_map(|token| {
        let role = match token.kind {
            TokenKind::Comment => Role::Comment,
            TokenKind::Str => Role::String,
            TokenKind::Number => Role::Number,
            TokenKind::Name | TokenKind::Keyword => Role::Annotation,
            TokenKind::Mark if text[token.bytes()] == *"=" => Role::Operator,
            TokenKind::Mark | TokenKind::Link(_) | TokenKind::LineEnd => return None,
        };
        Some(Word::new(token.bytes(), role))
    });
    feature.into_iter().chain(others)
}
