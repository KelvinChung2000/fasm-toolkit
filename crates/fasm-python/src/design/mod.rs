mod from_python;
mod to_python;

use crate::convert::{LineTypes, Members};
use fasm::{Constant, Link, Version};
use pyo3::intern;
use pyo3::prelude::*;
use std::cell::Cell;

/// The Python FASM++ classes and the members of `Version`, `Constant` and `Link`.
pub struct DesignTypes<'py> {
    py: Python<'py>,
    pub lines: &'static LineTypes,
    header: Bound<'py, PyAny>,
    instance: Bound<'py, PyAny>,
    setting: Bound<'py, PyAny>,
    number: Bound<'py, PyAny>,
    lut: Bound<'py, PyAny>,
    input: Bound<'py, PyAny>,
    not: Bound<'py, PyAny>,
    and: Bound<'py, PyAny>,
    xor: Bound<'py, PyAny>,
    or: Bound<'py, PyAny>,
    net: Bound<'py, PyAny>,
    net_statement: Bound<'py, PyAny>,
    outpin: Bound<'py, PyAny>,
    inpin: Bound<'py, PyAny>,
    pin: Bound<'py, PyAny>,
    pip_name: Bound<'py, PyAny>,
    route: Bound<'py, PyAny>,
    wire_name: Bound<'py, PyAny>,
    wire_step: Bound<'py, PyAny>,
    through: Bound<'py, PyAny>,
    prohibit: Bound<'py, PyAny>,
    region: Bound<'py, PyAny>,
    hop: Bound<'py, PyAny>,
    call: Bound<'py, PyAny>,
    design: Bound<'py, PyAny>,
    pub versions: Members<Version>,
    pub constants: Members<Constant>,
    links: Members<Link>,
    /// The number of calls that the design has so far, while it is read.
    calls: Cell<usize>,
}

impl<'py> DesignTypes<'py> {
    pub fn load(py: Python<'py>) -> PyResult<Self> {
        let design = py.import(intern!(py, "fasm_toolkit.design"))?;
        let device = py.import(intern!(py, "fasm_toolkit.device"))?;
        Ok(Self {
            py,
            lines: LineTypes::load(py)?,
            header: design.getattr(intern!(py, "Header"))?,
            instance: design.getattr(intern!(py, "Instance"))?,
            setting: design.getattr(intern!(py, "Setting"))?,
            number: design.getattr(intern!(py, "Number"))?,
            lut: design.getattr(intern!(py, "Lut"))?,
            input: design.getattr(intern!(py, "Input"))?,
            not: design.getattr(intern!(py, "Not"))?,
            and: design.getattr(intern!(py, "And"))?,
            xor: design.getattr(intern!(py, "Xor"))?,
            or: design.getattr(intern!(py, "Or"))?,
            net: design.getattr(intern!(py, "Net"))?,
            net_statement: design.getattr(intern!(py, "NetStatement"))?,
            outpin: design.getattr(intern!(py, "Outpin"))?,
            inpin: design.getattr(intern!(py, "Inpin"))?,
            pin: design.getattr(intern!(py, "Pin"))?,
            pip_name: device.getattr(intern!(py, "PipName"))?,
            route: design.getattr(intern!(py, "Route"))?,
            wire_name: design.getattr(intern!(py, "WireName"))?,
            wire_step: design.getattr(intern!(py, "WireStep"))?,
            through: design.getattr(intern!(py, "Through"))?,
            prohibit: design.getattr(intern!(py, "Prohibit"))?,
            region: design.getattr(intern!(py, "Region"))?,
            hop: design.getattr(intern!(py, "Hop"))?,
            call: design.getattr(intern!(py, "Call"))?,
            design: design.getattr(intern!(py, "Design"))?,
            versions: Members::load(
                &design.getattr(intern!(py, "Version"))?,
                [
                    (Version::V1, intern!(py, "V1")),
                    (Version::V2, intern!(py, "V2")),
                ],
            )?,
            constants: Members::load(
                &device.getattr(intern!(py, "Constant"))?,
                [
                    (Constant::Gnd, intern!(py, "GND")),
                    (Constant::Vcc, intern!(py, "VCC")),
                ],
            )?,
            links: Members::load(
                &design.getattr(intern!(py, "Link"))?,
                [
                    (Link::Path, intern!(py, "PATH")),
                    (Link::Gap, intern!(py, "GAP")),
                ],
            )?,
            calls: Cell::new(0),
        })
    }
}
