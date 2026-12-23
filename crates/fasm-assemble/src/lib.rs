//! The assembler of FASM++. It checks a flat design, writes its FASM and lifts FASM back.
//!
//! [`compile`] gives the FASM of a design and [`lift`] gives the design of FASM. [`assemble`]
//! takes the cells, the nets and the PIPs of a place-and-route tool.

mod bits;
mod compile;
mod flat;
mod hdl_words;
mod lift;
mod macros;
mod occupancy;
mod physical;
mod placement;
mod prepare;
mod prohibit;
mod route;
mod route_reader;
mod route_writer;
mod router;
mod search;
mod settings;
mod stub;
mod words;

pub use compile::{compile, diagnose, occupy};
pub use lift::{LiftError, LiftWarning, Lifted, lift};
pub use macros::{Footprint, PortWire, anchors, footprint};
pub use occupancy::Occupancy;
pub use physical::{NetDriver, PhysicalCell, PhysicalNet, PhysicalNetlist, assemble};
pub use route::{RouteOptions, route};
pub use search::{RouteSearch, Unroutable};
pub use stub::{Hdl, stub};
