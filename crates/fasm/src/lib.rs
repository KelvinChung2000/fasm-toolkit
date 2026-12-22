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
mod model;
mod parser;
mod writer;

pub use cursor::{Role, Token, Wanted, names, opened_instance, tokens, wanted};
pub use design::{
    Chain, Comment, Constant, CopyId, CopyRef, Design, Expression, FileId, Header, Hop, Include,
    Included, Instance, InstanceStatement, Item, LineStatement, Link, Lut, Macro, MacroItem, Net,
    NetStatement, NetStatementKind, Number, Pin, PipName, PlacedCopy, Placement, Port, PortPlace,
    PortRef, PortSlice, Reserve, ReserveKind, Route, RouteStart, Setting, SettingValue, Span, Step,
    Version, WireName,
};
pub use design_loader::{
    Disk, Files, IncludePlace, LoadError, LoadFault, load_design, load_design_from, with_line_feeds,
};
pub use design_parser::{is_name, is_site_name, parse_design};
pub use error::{ParseError, ValidationError};
pub use model::{Address, Annotation, Line, SetFeature, Value, ValueFormat};
pub use parser::parse;
pub use writer::{to_canonical_text, to_text};
