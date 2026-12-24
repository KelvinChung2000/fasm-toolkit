//! FPGA Assembly (FASM): typed lines, a parser and a writer.
//!
//! ```
//! let lines = fasm::parse("A.INIT[3:0] = 4'b1010 # LUT\n")?;
//! assert_eq!(lines[0].to_string(), "A.INIT[3:0] = 4'b1010 # LUT");
//! assert_eq!(fasm::to_canonical_text(&lines), "A.INIT[1]\nA.INIT[3]\n");
//! # Ok::<(), fasm::ParseError>(())
//! ```

mod error;
pub mod grammar;
mod model;
mod parser;
mod writer;

pub use error::{ParseError, ValidationError};
pub use model::{Address, Annotation, Line, Number, SetFeature, Value, ValueFormat};
pub use parser::{NumberedLine, numbered_lines, parse};
pub use writer::{to_canonical_text, to_text};
