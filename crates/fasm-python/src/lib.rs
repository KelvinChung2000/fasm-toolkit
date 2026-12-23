//! The `fasm_toolkit._native` module: the parser and the writer, on the Python line types.

mod chipdb;
mod convert;
mod design;
mod device;
mod tools;

use convert::{LineTypes, read_annotation, read_feature, read_line, tuple};
use fasm::{Line, LoadError, LoadFault, ParseError, Value};
use num_bigint::BigUint;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

pyo3::import_exception!(fasm_toolkit.errors, FasmLoadError);
pyo3::import_exception!(fasm_toolkit.errors, FasmSyntaxError);
pyo3::import_exception!(fasm_toolkit.errors, FasmValidationError);

fn parse_error(error: ParseError) -> PyErr {
    let text = error.to_string();
    parse_error_with(&error, &text)
}

fn parse_error_with(error: &ParseError, text: &str) -> PyErr {
    let message = format!("Parse error - {text}");
    match error {
        ParseError::Syntax { .. } => FasmSyntaxError::new_err(message),
        ParseError::Invalid { .. } => FasmValidationError::new_err(message),
    }
}

/// A fault in the text of the main file has the same message as that of [`parse`].
fn load_error(error: LoadError) -> PyErr {
    let text = error.to_string();
    match error.fault {
        LoadFault::Parse(fault) if error.imported_by.is_none() => parse_error(fault),
        LoadFault::Parse(fault) => parse_error_with(&fault, &text),
        LoadFault::Read(_) | LoadFault::Cycle(_) => FasmLoadError::new_err(text),
    }
}

/// Parse FASM text to a tuple of lines.
#[pyfunction]
fn parse<'py>(py: Python<'py>, text: &str) -> PyResult<Bound<'py, PyTuple>> {
    let lines = py.detach(|| fasm::parse(text)).map_err(parse_error)?;
    let types = LineTypes::load(py)?;
    tuple(py, &lines, |line| types.line(py, line))
}

/// Write one value, such as ``8'h2A``.
#[pyfunction]
fn value_to_str(value: BigUint, width: u64, value_format: &Bound<'_, PyAny>) -> PyResult<String> {
    let format = LineTypes::load(value_format.py())?.read_format(value_format)?;
    let value = Value {
        bits: value,
        format,
    };
    Ok(value.sized(width).to_string())
}

/// Write one feature assignment.
#[pyfunction]
fn feature_to_str(feature: &Bound<'_, PyAny>) -> PyResult<String> {
    let types = LineTypes::load(feature.py())?;
    Ok(read_feature(types, feature)?.written(feature)?.to_string())
}

/// Write one annotation, such as ``name = "value"``.
#[pyfunction]
fn annotation_to_str(annotation: (String, String)) -> PyResult<String> {
    Ok(read_annotation(annotation)?.to_string())
}

/// Write one line as it would be in a file.
#[pyfunction]
fn line_to_str(line: &Bound<'_, PyAny>) -> PyResult<String> {
    Ok(read_line(LineTypes::load(line.py())?, line)?.to_string())
}

/// Write the lines as FASM text, sorted and unique when ``canonical``.
#[pyfunction]
fn lines_to_str(lines: &Bound<'_, PyAny>, canonical: bool) -> PyResult<String> {
    let types = LineTypes::load(lines.py())?;
    let mut read = Vec::new();
    for line in lines.try_iter()? {
        let line = line?;
        if !canonical {
            read.push(read_line(types, &line)?);
            continue;
        }
        let set_feature = line.get_item(0)?;
        if !set_feature.is_none() {
            let set_feature = read_feature(types, &set_feature)?.any_format();
            read.push(Line::from(set_feature));
        }
    }
    Ok(lines.py().detach(|| {
        if canonical {
            fasm::to_canonical_text(&read)
        } else {
            fasm::to_text(&read)
        }
    }))
}

/// Return the text of a FASM or FASM++ file with normal white space.
#[pyfunction]
fn format_text(py: Python<'_>, text: &str) -> PyResult<String> {
    py.detach(|| fasm::format(text)).map_err(parse_error)
}

#[pymodule]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_function(wrap_pyfunction!(parse, module)?)?;
    module.add_function(wrap_pyfunction!(value_to_str, module)?)?;
    module.add_function(wrap_pyfunction!(feature_to_str, module)?)?;
    module.add_function(wrap_pyfunction!(annotation_to_str, module)?)?;
    module.add_function(wrap_pyfunction!(line_to_str, module)?)?;
    module.add_function(wrap_pyfunction!(lines_to_str, module)?)?;
    module.add_function(wrap_pyfunction!(format_text, module)?)?;
    module.add_function(wrap_pyfunction!(chipdb::add_fasm_names, module)?)?;
    tools::register(module)?;
    Ok(())
}
