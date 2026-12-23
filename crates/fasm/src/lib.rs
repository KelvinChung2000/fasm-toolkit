//! FPGA Assembly (FASM): typed lines, a parser and a writer.
//!
//! ```
//! let lines = fasm::parse("A.INIT[3:0] = 4'b1010 # LUT\n")?;
//! assert_eq!(lines[0].to_string(), "A.INIT[3:0] = 4'b1010 # LUT");
//! assert_eq!(fasm::to_canonical_text(&lines), "A.INIT[1]\nA.INIT[3]\n");
//! # Ok::<(), fasm::ParseError>(())
//! ```

mod design;
mod design_parser;
mod design_writer;
mod error;
mod files;
pub mod language;
mod model;
mod parser;
mod source;
mod writer;

pub use design::{
    Call, CallId, Constant, Design, Expression, FileId, Header, Hop, Instance, InstanceStatement,
    Item, LineStatement, Link, Lut, Net, NetStatement, NetStatementKind, Number, Pin, PipName,
    Prohibit, ProhibitKind, Route, RouteStart, Setting, SettingValue, Span, Step, Version,
    WireName,
};
pub use design_parser::parse_design;
pub use error::{ParseError, ValidationError};
pub use files::{Files, ImportPlace, LoadError, LoadFault, with_line_feeds};
pub use model::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
pub use parser::{is_name, is_program, is_site_name, parse};
pub use source::{Source, format, load_source, load_source_from};
pub use writer::{to_canonical_text, to_text};
