//! The language of FASM++ version 2: its syntax tree, a parser and a formatter.
//!
//! ```
//! use fasm::{FileId, language::parse_program};
//!
//! let text = "fasmpp 2\ndesign d for \"p\"\n\nn=a.O  ~> b.I # gap\n";
//! let program = parse_program(text, FileId::MAIN)?;
//! assert_eq!(program.to_string(), "fasmpp 2\ndesign d for \"p\"\n\nn = a.O ~> b.I # gap\n");
//! # Ok::<(), fasm::ParseError>(())
//! ```

mod cursor;
mod feature;
mod lexer;
mod loader;
mod parser;
mod tree;
mod writer;

pub use lexer::{Token, TokenKind, tokens};
pub(crate) use loader::load_imports;
pub use loader::{LoadedFile, LoadedProgram};
pub use parser::{parse_expression, parse_program};
pub use tree::{
    Argument, Assign, Assigned, Binary, BinaryOperator, Block, Branch, Call, Comment,
    ConfigStatement, Configure, Entry, EntryBits, Expression, ExpressionKind, Feature, For,
    Function, Header, Hop, If, Import, Item, Located, Macro, Margin, Name, NonEmpty, Notes,
    Parameter, Path, Postfix, Program, Statement, Step, Target, TargetStep, TextRange, Type,
    UnaryOperator,
};
