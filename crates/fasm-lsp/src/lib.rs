//! A language server for FASM++.
//!
//! It shows every fault of a design while the design is typed, and looks up names in the design
//! and in the device.

mod faults;
mod files;
mod highlight;
mod look_up;
mod server;
mod text;
mod tree;
mod worker;

pub use server::{ServerError, run, serve};
