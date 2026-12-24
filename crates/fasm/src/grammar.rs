//! The parts of the grammar of a line, for a language that has the same values and annotations.

pub use crate::parser::{
    ValueText, address, annotations, checked_address, is_word, number, string, syntax_error,
    unexpected, value,
};
pub use crate::writer::{Quoted, braced};
