//! FPGA Assembly (FASM): typed lines, a parser and a writer.
//!
//! ```
//! let lines = fasm::parse("A.INIT[3:0] = 4'b1010 # LUT\n")?;
//! assert_eq!(lines[0].to_string(), "A.INIT[3:0] = 4'b1010 # LUT");
//! assert_eq!(fasm::to_canonical_text(&lines), "A.INIT[1]\nA.INIT[3]\n");
//! # Ok::<(), fasm::ParseError>(())
//! ```

mod cursor;
mod design;
mod design_loader;
mod design_parser;
mod design_writer;
mod error;
mod grammar;
pub mod language;
mod model;
mod parser;
mod source;
mod tokens;
mod writer;

pub use cursor::{Wanted, opened_instance, statement_start, wanted};
pub use design::{
    Comment, Constant, CopyId, Design, Direction, Expression, FileId, Header, Hop, Import,
    Imported, Instance, InstanceStatement, Item, LineStatement, Link, Lut, Macro, MacroItem, Net,
    NetStatement, NetStatementKind, Number, Pin, PipName, Place, PlacedCopy, Port, PortPlace,
    Prohibit, ProhibitKind, Reserve, ReserveKind, Route, RouteEnd, RouteStart, Setting,
    SettingValue, Span, Step, Steps, Version, WireName,
};
pub use design_loader::{
    Disk, Files, ImportPlace, LoadError, LoadFault, load_design_from, with_line_feeds,
};
pub use design_parser::{is_name, is_site_name, parse_design};
pub use error::{ParseError, ValidationError};
pub use model::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
pub use parser::parse;
pub use source::{Source, format, is_program, load_source};
pub use tokens::{Role, Token, Tokenizer, unquoted};
pub use writer::{to_canonical_text, to_text};
