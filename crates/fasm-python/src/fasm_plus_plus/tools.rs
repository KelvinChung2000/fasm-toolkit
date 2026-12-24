use super::design::DesignTypes;
use crate::chip_database::{
    PyDevice, PyRoutes, UnknownNameError, UnroutableError, device_error, node_id, pin_directions,
};
use crate::plain_fasm::{
    FasmSyntaxError, FasmValidationError, parse_error, parse_error_with, read_line,
};
use crate::python::{Members, tuple};
use fasm_assemble::{
    Footprint, Hdl, LiftError, LiftWarning, Occupancy, RouteOptions, anchors, compile, footprint,
    lift, occupy, route, stub,
};
use fasm_device::{Device, PipId, SearchSpace, SiteId};
use fasm_elaborate::{DesignError, ReadError, Renamed, load_design, write_design};
use fasmpp::language::{Expression, LoadedProgram, parse_expression};
use fasmpp::{Design, LoadError, LoadFault};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use self_cell::self_cell;
use std::path::{Path, PathBuf};
use std::sync::Arc;

pyo3::import_exception!(fasm_toolkit.errors, FasmLoadError);
pyo3::import_exception!(fasm_toolkit.errors, LanguageServerError);

self_cell!(
    struct OccupancyCell {
        owner: Arc<Device>,
        #[covariant]
        dependent: Occupancy,
    }
);

/// The parts of a device that a design does not use.
#[derive(Clone)]
struct FreeParts(Arc<OccupancyCell>);

impl SearchSpace for FreeParts {
    fn device(&self) -> &Device {
        self.0.borrow_owner()
    }

    fn is_free(&self, pip: PipId) -> bool {
        self.0.borrow_dependent().is_free(pip)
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

fn design_error(py: Python<'_>, error: &DesignError) -> PyResult<PyErr> {
    let compiler = py.import(intern!(py, "fasm_toolkit.compiler"))?;
    let diagnostic = compiler.getattr(intern!(py, "Diagnostic"))?;
    let via_type = compiler.getattr(intern!(py, "Via"))?;
    let types = DesignTypes::load(py)?;
    let diagnostics = tuple(py, &error.diagnostics, |found| {
        let suggestions = found.fault.suggestions();
        let suggestions = tuple(py, suggestions, |name| types.pip_name(name))?;
        let message = found.fault.to_string();
        let (file, via) = (found.location.as_ref())
            .map(|location| (location.file.as_ref(), location.via.as_slice()))
            .unwrap_or_default();
        let via = tuple(py, via, |via| {
            via_type.call1((&via.call, via.line, &via.file))
        })?;
        let code = found.fault.code();
        diagnostic.call1((message, found.line(), code, suggestions, file, via))
    })?;
    let error = compiler.getattr(intern!(py, "DesignError"))?;
    Ok(PyErr::from_value(error.call1((diagnostics,))?))
}

fn checked<T>(py: Python<'_>, result: Result<T, DesignError>) -> PyResult<T> {
    result.or_else(|error| Err(design_error(py, &error)?))
}

fn compiled(py: Python<'_>, design: &Design, device: &Device) -> PyResult<Vec<fasm::Line>> {
    checked(py, py.detach(|| compile(design, device)))
}

fn read_design(py: Python<'_>, path: &Path, device: &Device) -> PyResult<Design> {
    let design = py.detach(|| load_design(path, device));
    design.or_else(|error| {
        Err(match error {
            ReadError::Load(error) => load_error(error),
            ReadError::Design(error) => design_error(py, &error)?,
        })
    })
}

/// Return the text of a FASM or FASM++ file with normal white space.
#[pyfunction]
pub fn format_text(py: Python<'_>, text: &str) -> PyResult<String> {
    py.detach(|| fasmpp::format(text)).map_err(parse_error)
}

/// Read a FASM or FASM++ file to a flat design.
#[pyfunction(name = "load_design")]
#[pyo3(signature = (path, *, device))]
pub fn load_flat_design<'py>(
    path: PathBuf,
    device: &Bound<'py, PyDevice>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = device.py();
    let design = read_design(py, &path, &device.get().device)?;
    DesignTypes::load(py)?.design(&design)
}

/// Write a design as a program, or as FASM. Return the text, and the old and the new
/// name of each cell and net that has another name in it.
#[pyfunction(name = "write_design")]
#[pyo3(signature = (design, *, device))]
pub fn write_flat_design(
    design: &Bound<'_, PyAny>,
    device: &Bound<'_, PyDevice>,
) -> PyResult<(String, Vec<(String, String)>)> {
    let py = design.py();
    let design = DesignTypes::load(py)?.read_design(design)?;
    let device = &device.get().device;
    let written = py.detach(|| write_design(&design, device));
    let written = checked(py, written)?;
    let renamed = written.renamed.into_iter();
    let renamed = renamed.map(|Renamed { name, new_name, .. }| (name, new_name));
    Ok((written.text, renamed.collect()))
}

/// Compile a design to a tuple of FASM lines.
#[pyfunction]
#[pyo3(signature = (design, *, device))]
pub fn compile_design<'py>(
    design: &Bound<'py, PyAny>,
    device: &Bound<'py, PyDevice>,
) -> PyResult<Bound<'py, PyTuple>> {
    let py = design.py();
    let types = DesignTypes::load(py)?;
    let lines = compiled(py, &types.read_design(design)?, &device.get().device)?;
    tuple(py, &lines, |line| types.lines.line(py, line))
}

/// Compile a FASM++ file, whose header names a part, to FASM text.
#[pyfunction]
#[pyo3(signature = (path, *, device))]
pub fn compile_file(path: PathBuf, device: &Bound<'_, PyDevice>) -> PyResult<String> {
    let py = device.py();
    let design = read_design(py, &path, &device.get().device)?;
    if design.header.is_none() {
        return Err(FasmValidationError::new_err(
            "no design statement names a part",
        ));
    }
    Ok(fasm::to_text(compiled(py, &design, &device.get().device)?))
}

/// Return a design with a path in the place of each gap.
#[pyfunction(name = "route")]
#[pyo3(signature = (design, *, device, nets))]
pub fn route_design<'py>(
    design: &Bound<'py, PyAny>,
    device: &Bound<'py, PyDevice>,
    nets: Vec<String>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = design.py();
    let types = DesignTypes::load(py)?;
    let design = types.read_design(design)?;
    let device = &device.get().device;
    let routed = py.detach(|| route(&design, device, &RouteOptions { nets }));
    types.design(&checked(py, routed)?)
}

/// The program at `path` and what the user names in it.
struct Source {
    program: LoadedProgram,
    macros: Vec<Expression>,
}

impl Source {
    fn read(py: Python<'_>, path: &Path, macros: &[String]) -> PyResult<Self> {
        let source = py
            .detach(|| fasmpp::load_source(path))
            .map_err(load_error)?;
        let fasmpp::Source::Program(program) = source else {
            return Err(FasmValidationError::new_err(
                "only FASM++ has macros. Name a file that starts with `design NAME for \"PART\"`",
            ));
        };
        let macros = macros.iter().map(|text| {
            parse_expression(text).map_err(|error| {
                FasmSyntaxError::new_err(format!("Parse error - macro `{text}`: {error}"))
            })
        });
        Ok(Self {
            program,
            macros: macros.collect::<PyResult<_>>()?,
        })
    }
}

/// Return the Bels where a macro has no fault.
#[pyfunction(name = "anchors")]
#[pyo3(signature = (macro_, path, *, device))]
pub fn find_anchors<'py>(
    macro_: String,
    path: PathBuf,
    device: &Bound<'py, PyDevice>,
) -> PyResult<Bound<'py, PyTuple>> {
    let py = device.py();
    let source = Source::read(py, &path, &[macro_])?;
    let device = &device.get().device;
    let sites = py.detach(|| anchors(&source.program, &source.macros[0], device));
    let sites = checked(py, sites)?.into_iter();
    PyTuple::new(py, sites.map(|site| site.0))
}

/// Return what a macro uses of a device at one Bel.
#[pyfunction(name = "footprint")]
#[pyo3(signature = (macro_, path, *, bel, device))]
pub fn find_footprint<'py>(
    macro_: String,
    path: PathBuf,
    bel: u32,
    device: &Bound<'py, PyDevice>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = device.py();
    let source = Source::read(py, &path, &[macro_])?;
    let device = &device.get().device;
    let found = py.detach(|| footprint(&source.program, &source.macros[0], SiteId(bel), device));
    footprint_record(py, &checked(py, found)?)
}

fn footprint_record<'py>(py: Python<'py>, footprint: &Footprint) -> PyResult<Bound<'py, PyAny>> {
    let device = py.import(intern!(py, "fasm_toolkit.device"))?;
    let directions = pin_directions(&device)?;
    let port_wire = device.getattr(intern!(py, "PortWire"))?;
    let ports = tuple(py, &footprint.ports, |port| {
        let direction = directions.member(py, port.direction);
        port_wire.call1((&port.name, port.wire.raw(), direction))
    })?;
    let sites = PyTuple::new(py, footprint.sites.iter().map(|site| site.0))?;
    let pips = PyTuple::new(py, footprint.pips.iter().map(|pip| pip.raw()))?;
    (device.getattr(intern!(py, "Footprint"))?).call1((sites, pips, ports))
}

/// Return the text of one black box for each macro.
#[pyfunction(name = "stub")]
#[pyo3(signature = (path, macros, *, device, hdl))]
pub fn write_stub(
    path: PathBuf,
    macros: Vec<String>,
    device: &Bound<'_, PyDevice>,
    hdl: &Bound<'_, PyAny>,
) -> PyResult<String> {
    let py = device.py();
    let members = Members::load(
        &(py.import(intern!(py, "fasm_toolkit.macros"))?).getattr(intern!(py, "Hdl"))?,
        [
            (Hdl::Verilog, intern!(py, "VERILOG")),
            (Hdl::Vhdl, intern!(py, "VHDL")),
        ],
    )?;
    let hdl = members.read(hdl, "an Hdl")?;
    let source = Source::read(py, &path, &macros)?;
    let device = &device.get().device;
    let text = py.detach(|| stub(&source.program, &source.macros, device, hdl));
    checked(py, text)
}

/// What a design uses of a device.
#[pyclass(frozen, module = "fasm_toolkit._native", name = "Occupancy")]
pub struct PyOccupancy {
    device: Py<PyDevice>,
    cell: Arc<OccupancyCell>,
}

#[pymethods]
impl PyOccupancy {
    /// An empty occupancy of ``device``.
    #[new]
    fn new(device: Bound<'_, PyDevice>) -> Self {
        let owner = device.get().device.clone();
        Self {
            cell: Arc::new(OccupancyCell::new(owner, |device| Occupancy::new(device))),
            device: device.unbind(),
        }
    }

    #[getter]
    fn device(&self, py: Python<'_>) -> Py<PyDevice> {
        self.device.clone_ref(py)
    }

    /// The user of each driven node.
    #[getter]
    fn drivers<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let drivers = PyDict::new(py);
        for (node, driver) in &self.cell.borrow_dependent().drivers {
            drivers.set_item(node.0.raw(), driver.to_string())?;
        }
        Ok(drivers)
    }

    /// The cell at each used site.
    #[getter]
    fn sites<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let sites = PyDict::new(py);
        for (site, instance) in &self.cell.borrow_dependent().sites {
            sites.set_item(site.0, instance)?;
        }
        Ok(sites)
    }

    /// The nodes of each net, by the node of its outpin.
    #[getter]
    fn reached<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyDict>> {
        let reached = PyDict::new(py);
        for (root, nodes) in &self.cell.borrow_dependent().reached {
            let nodes: Vec<u64> = nodes.iter().map(|node| node.0.raw()).collect();
            reached.set_item(root.0.raw(), pyo3::types::PySet::new(py, nodes)?)?;
        }
        Ok(reached)
    }

    /// Whether a net could add ``pip`` without a new fault.
    fn is_free(&self, pip: u64) -> bool {
        self.cell.borrow_dependent().is_free(PipId::from_raw(pip))
    }

    /// Whether a ``prohibit`` keeps ``node`` free.
    fn is_prohibited(&self, node: u64) -> bool {
        self.cell.borrow_dependent().is_prohibited(node_id(node))
    }

    /// Whether a ``prohibit`` keeps ``site`` free.
    fn is_site_prohibited(&self, site: u32) -> bool {
        self.cell
            .borrow_dependent()
            .is_site_prohibited(SiteId(site))
    }
}

/// Return what a design uses of ``device``. Its nets may be incomplete.
#[pyfunction(name = "occupy")]
#[pyo3(signature = (design, *, device))]
pub fn occupy_design(
    design: &Bound<'_, PyAny>,
    device: &Bound<'_, PyDevice>,
) -> PyResult<PyOccupancy> {
    let py = design.py();
    let design = DesignTypes::load(py)?.read_design(design)?;
    let owner = device.get().device.clone();
    let cell = py.detach(|| OccupancyCell::try_new(owner, |device| occupy(&design, device)));
    Ok(PyOccupancy {
        device: device.clone().unbind(),
        cell: Arc::new(checked(py, cell)?),
    })
}

/// Search every route with the fewest PIPs from the net that ``source`` drives.
#[pyfunction]
#[pyo3(signature = (*, source, sink, occupancy, max_pips))]
pub fn find_routes(
    source: u64,
    sink: u64,
    occupancy: &Bound<'_, PyOccupancy>,
    max_pips: usize,
) -> PyResult<PyRoutes> {
    let [source, sink] = [source, sink].map(node_id);
    let cell = &occupancy.get().cell;
    let start = cell.borrow_dependent().route_start(source, sink);
    let start = start.map_err(|error| UnroutableError::new_err(error.to_string()))?;
    PyRoutes::new(FreeParts(Arc::clone(cell)), &start, sink, max_pips)
}

/// A design and the name and PIP count of each net without a driver.
type LiftedDesign<'py> = (Bound<'py, PyAny>, Vec<(String, usize)>);

/// Lift nextpnr FASM lines to a design and the nets left as plain lines.
#[pyfunction(name = "lift")]
#[pyo3(signature = (lines, *, device, name, part))]
pub fn lift_lines<'py>(
    lines: &Bound<'py, PyAny>,
    device: &Bound<'py, PyDevice>,
    name: &str,
    part: Option<&str>,
) -> PyResult<LiftedDesign<'py>> {
    let py = lines.py();
    let types = DesignTypes::load(py)?;
    let read: Vec<_> = (lines.try_iter()?)
        .map(|line| read_line(types.lines, &line?))
        .collect::<PyResult<_>>()?;
    let device = &device.get().device;
    let lifted = py.detach(|| lift(&read, device.as_ref(), name, part));
    let lifted = lifted.or_else(|error| {
        Err(match error {
            LiftError::NoNets | LiftError::PartNotGiven { .. } | LiftError::WrongPart { .. } => {
                FasmValidationError::new_err(error.to_string())
            }
            LiftError::UnknownPart { .. } => UnknownNameError::new_err(error.to_string()),
            LiftError::Device(error) => device_error(error),
            LiftError::Design(error) => design_error(py, &error)?,
        })
    })?;
    let warnings = (lifted.warnings.into_iter())
        .map(|LiftWarning::NoDriver { net, pips }| (net, pips))
        .collect();
    Ok((types.design(&lifted.design)?, warnings))
}

/// Serve an editor over stdin and stdout until it tells the server to stop. Without a
/// ``device``, designs are not checked against one.
#[pyfunction]
#[pyo3(signature = (*, device))]
pub fn serve_editor(py: Python<'_>, device: Option<&Bound<'_, PyDevice>>) -> PyResult<()> {
    let device = device.map(|device| Arc::clone(&device.get().device));
    py.detach(|| fasm_lsp::serve(device))
        .map_err(|error| LanguageServerError::new_err(error.to_string()))
}
