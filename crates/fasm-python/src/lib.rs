//! The `fasm_toolkit._native` module.

mod plain_fasm;

use pyo3::prelude::*;

#[pymodule]
mod _native {
    #[pymodule_export]
    use super::plain_fasm::{
        annotation_to_str, feature_to_str, line_to_str, lines_to_str, parse, value_to_str,
    };
}
