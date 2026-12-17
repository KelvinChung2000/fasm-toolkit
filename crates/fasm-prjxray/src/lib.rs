//! A Project X-Ray 7-series database read as a [`fasm_device::Sites`] device.
//!
//! IDs follow the order of the database's JSON files, so two loads of one part
//! number everything alike.

mod database;
mod device;
mod series7;
mod tile_type;

pub use database::LoadError;
pub use device::{NodeId, PipId, PrjxrayDevice, SiteId, TileId, WireId};
