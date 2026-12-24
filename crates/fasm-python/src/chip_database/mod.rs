//! The chip database: its FASM names, the device and the route search.

mod device;
mod names;

use crate::python::Members;
pub use device::{PyDevice, PyRoutes, device_error, node_id};
use himbaechel_device::{Constant, PinDirection, PipKind};
pub use names::add_fasm_names;
use pyo3::intern;
use pyo3::prelude::*;

pyo3::import_exception!(fasm_toolkit.errors, DeviceDatabaseError);
pyo3::import_exception!(fasm_toolkit.errors, UnknownNameError);
pyo3::import_exception!(fasm_toolkit.errors, UndocumentedPipError);
pyo3::import_exception!(fasm_toolkit.errors, UnroutableError);
pyo3::import_exception!(fasm_toolkit.errors, UnsupportedSiteError);

fn pip_kinds(device: &Bound<'_, PyModule>) -> PyResult<Members<PipKind>> {
    let py = device.py();
    Members::load(
        &device.getattr(intern!(py, "PipKind"))?,
        [
            (PipKind::Programmable, intern!(py, "PROGRAMMABLE")),
            (PipKind::Always, intern!(py, "ALWAYS")),
            (PipKind::Default, intern!(py, "DEFAULT")),
            (PipKind::Hint, intern!(py, "HINT")),
            (PipKind::Undocumented, intern!(py, "UNDOCUMENTED")),
        ],
    )
}

pub fn pin_directions(device: &Bound<'_, PyModule>) -> PyResult<Members<PinDirection>> {
    let py = device.py();
    Members::load(
        &device.getattr(intern!(py, "PinDirection"))?,
        [
            (PinDirection::Input, intern!(py, "INPUT")),
            (PinDirection::Output, intern!(py, "OUTPUT")),
        ],
    )
}

pub fn constants(device: &Bound<'_, PyModule>) -> PyResult<Members<Constant>> {
    let py = device.py();
    Members::load(
        &device.getattr(intern!(py, "Constant"))?,
        [
            (Constant::Gnd, intern!(py, "GND")),
            (Constant::Vcc, intern!(py, "VCC")),
        ],
    )
}
