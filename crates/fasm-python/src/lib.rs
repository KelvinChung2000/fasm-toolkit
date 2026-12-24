//! The `fasm_toolkit._native` module. `chip_database` and `plain_fasm` use no other part,
//! and `fasm_plus_plus` uses both.

mod chip_database;
mod fasm_plus_plus;
mod plain_fasm;
mod python;

use pyo3::prelude::*;

#[pymodule]
mod _native {
    #[pymodule_export]
    use super::chip_database::{PyDevice, PyRoutes, add_fasm_names};
    #[pymodule_export]
    use super::fasm_plus_plus::{
        PyOccupancy, compile_design, compile_file, find_anchors, find_footprint, find_routes,
        format_text, lift_lines, load_flat_design, occupy_design, route_design, serve_editor,
        write_flat_design, write_stub,
    };
    #[pymodule_export]
    use super::plain_fasm::{
        annotation_to_str, feature_to_str, line_to_str, lines_to_str, parse, value_to_str,
    };
}
