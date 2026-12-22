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
mod model;
mod parser;
mod writer;

pub use design::{
    Constant, Design, Expression, Header, Instance, InstanceStatement, Item, LineStatement, Lut,
    Net, NetStatement, NetStatementKind, Number, Pin, PipName, Route, RouteStart, Setting,
    SettingValue, Span, Step, Version, WireName,
};
pub use design_parser::{is_name, is_site_name, parse_design};
pub use error::{ParseError, ValidationError};
pub use model::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
pub use parser::parse;
pub use writer::{to_canonical_text, to_text};
