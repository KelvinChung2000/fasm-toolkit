//! A language server for FASM++.
//!
//! It shows every fault of a design while the design is typed, and looks up names in the design
//! and in the device.

mod complete;
mod faults;
mod files;
mod highlight;
mod hover;
mod look_up;
mod outline;
mod server;
mod text;
mod tree;
mod version1;
mod worker;

pub use server::{ServerError, run, serve};
