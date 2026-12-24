//! Conversions between Rust and Python for extension modules that take or give the lines of
//! `fasm_toolkit`. The Python package must be installed.

mod lines;
mod python;

use fasm::ParseError;
pub use lines::{
    FeatureParts, LineTypes, read_annotation, read_annotations, read_feature, read_line,
};
use pyo3::prelude::*;
pub use python::{Members, read_all, read_field, tuple, unexpected};

pyo3::import_exception!(fasm_toolkit.errors, FasmSyntaxError);
pyo3::import_exception!(fasm_toolkit.errors, FasmValidationError);

pub fn parse_error(error: ParseError) -> PyErr {
    let text = error.to_string();
    parse_error_with(&error, &text)
}

pub fn parse_error_with(error: &ParseError, text: &str) -> PyErr {
    let message = format!("Parse error - {text}");
    match error {
        ParseError::Syntax { .. } => FasmSyntaxError::new_err(message),
        ParseError::Invalid { .. } => FasmValidationError::new_err(message),
    }
}
