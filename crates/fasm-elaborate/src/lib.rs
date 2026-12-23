//! The elaboration of FASM++. It turns a program into a flat design for a device.
//!
//! [`evaluate`] runs a program and [`load_design`] reads a file. [`write_design`] gives the text
//! of a flat design. A [`Fault`] is what a design does wrong, here and in the assembler.

mod evaluate;
pub mod fault;
mod source;
pub mod unknown;

pub use evaluate::{
    FlatProgram, Hardware, Kind, LIBRARY, LibraryFunction, LibraryParameter, LoneMacro, Meaning,
    NameMeaning, NameUse, NamedEnd, NamedValue, Offset, Owner, PlacedMacro, ProgramFault,
    Reachable, Renamed, Role, Subject, addressed, evaluate, flat_program, name_at, names_at,
    with_macro,
};
pub use fault::{DesignError, Diagnostic, Fault, Location, Obstacle, TableEntry, Via, WireDriver};
pub use source::{ReadError, WrittenDesign, load_design, write_design};
