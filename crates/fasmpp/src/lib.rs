//! FASM++: designs on a device, as a typed language and as a flat model.
//!
//! [`load_source`] reads a file of FASM or FASM++. [`language`] has the syntax tree of a program,
//! and a [`Design`] has the cells, the nets and the lines without the language.

mod design;
mod design_writer;
mod files;
pub mod language;
mod source;

pub use design::{
    Call, CallId, Design, Expression, FileId, Header, Hop, Instance, InstanceStatement, Item,
    LineStatement, Link, Lut, Net, NetStatement, NetStatementKind, Pin, Prohibit, ProhibitKind,
    Route, RouteStart, Setting, SettingValue, Span, Step,
};
pub use files::{Files, ImportPlace, LoadError, LoadFault, with_line_feeds};
pub use source::{Source, format, is_program, load_source, load_source_from};
