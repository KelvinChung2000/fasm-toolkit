use crate::convert::read_line;
use crate::design::{DesignTypes, unexpected};
use crate::device::{DeviceTypes, PyDevice, UnknownNameError, device_error};
use crate::{FasmSyntaxError, FasmValidationError, load_error};
use fasm::Design;
use fasm::language::{Expression, LoadedProgram, parse_expression};
use fasm_device::{
    DesignError, Device, Hdl, LiftError, LiftWarning, NodeId, Occupancy, PipId, ReadError, Renamed,
    RouteOptions, RouteSearch, SiteId, Unroutable, WireId, anchors, compile, footprint, lift,
    load_design, occupy, route, stub, upgrade, write_design,
};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use self_cell::self_cell;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

pyo3::import_exception!(fasm_toolkit.errors, LanguageServerError);
pyo3::import_exception!(fasm_toolkit.errors, UnroutableError);

self_cell!(
    struct OccupancyCell {
        owner: Arc<Device>,
        #[covariant]
        dependent: Occupancy,
    }
);

type Routes<'a> = Mutex<Box<dyn Iterator<Item = Vec<PipId>> + Send + 'a>>;

self_cell!(
    struct RoutesCell {
        owner: Arc<OccupancyCell>,
        #[not_covariant]
        dependent: Routes,
    }
);

fn design_error(py: Python<'_>, error: &DesignError) -> PyResult<PyErr> {
    let compiler = py.import(intern!(py, "fasm_toolkit.compiler"))?;
    let diagnostic = compiler.getattr(intern!(py, "Diagnostic"))?;
    let via_type = compiler.getattr(intern!(py, "Via"))?;
    let types = DeviceTypes::load(py)?;
    let designs = DesignTypes::load(py)?;
    let diagnostics: Vec<_> = (error.diagnostics.iter())
        .map(|found| {
            let suggestions: Vec<_> = (found.fault.suggestions().iter())
                .map(|name| types.pip_name(name))
                .collect::<PyResult<_>>()?;
            let suggestions = PyTuple::new(py, suggestions)?;
            let message = found.fault.to_string();
            let (file, via) = (found.location.as_ref())
                .map(|location| (location.file.as_ref(), location.via.as_slice()))
                .unwrap_or_default();
            let via: Vec<_> = (via.iter())
                .map(|via| via_type.call1((&via.call, via.line, &via.file)))
                .collect::<PyResult<_>>()?;
            let via = PyTuple::new(py, via)?;
            let code = found.fault.code();
            let version = designs.version(found.fault.version());
            diagnostic.call1((message, found.line(), code, suggestions, file, via, version))
        })
        .collect::<PyResult<_>>()?;
    let error = compiler.getattr(intern!(py, "DesignError"))?;
    Ok(PyErr::from_value(
        error.call1((PyTuple::new(py, diagnostics)?,))?,
    ))
}

fn compiled(py: Python<'_>, design: &Design, device: &Device) -> PyResult<Vec<fasm::Line>> {
    let compiled = py.detach(|| compile(design, device));
    compiled.or_else(|error| Err(design_error(py, &error)?))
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

/// Write a design in the language of its version. Return the text, and the old and the new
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
    let written = written.or_else(|error| Err(design_error(py, &error)?))?;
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
    let lines: Vec<_> = (lines.iter())
        .map(|line| types.lines.line(line))
        .collect::<PyResult<_>>()?;
    PyTuple::new(py, lines)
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
    types.design(&routed.or_else(|error| Err(design_error(py, &error)?))?)
}

/// The program at `path` and what the user names in it.
struct Source {
    program: LoadedProgram,
    macros: Vec<Expression>,
}

impl Source {
    fn read(py: Python<'_>, path: &Path, macros: &[String]) -> PyResult<Self> {
        let source = py.detach(|| fasm::load_source(path)).map_err(load_error)?;
        let fasm::Source::Program(program) = source else {
            return Err(FasmValidationError::new_err(
                "only FASM++ version 2 has macros. Name a file that starts with `fasmpp 2`",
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
    let sites = sites.or_else(|error| Err(design_error(py, &error)?))?;
    PyTuple::new(py, sites.into_iter().map(|site| site.0))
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
    DeviceTypes::load(py)?.footprint(&found.or_else(|error| Err(design_error(py, &error)?))?)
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
    let member = (py.import(intern!(py, "fasm_toolkit.macros"))?).getattr(intern!(py, "Hdl"))?;
    let hdl = if hdl.is(member.getattr(intern!(py, "VERILOG"))?) {
        Hdl::Verilog
    } else if hdl.is(member.getattr(intern!(py, "VHDL"))?) {
        Hdl::Vhdl
    } else {
        return Err(unexpected(hdl, "an Hdl"));
    };
    let source = Source::read(py, &path, &macros)?;
    let device = &device.get().device;
    let text = py.detach(|| stub(&source.program, &source.macros, device, hdl));
    text.or_else(|error| Err(design_error(py, &error)?))
}

/// Return the version 2 form of a design.
#[pyfunction(name = "upgrade")]
#[pyo3(signature = (design, *, device))]
pub fn upgrade_design<'py>(
    design: &Bound<'py, PyAny>,
    device: &Bound<'py, PyDevice>,
) -> PyResult<Bound<'py, PyAny>> {
    let py = design.py();
    let types = DesignTypes::load(py)?;
    let design = types.read_design(design)?;
    let device = &device.get().device;
    let upgraded = py.detach(|| upgrade(&design, device));
    types.design(&upgraded.or_else(|error| Err(design_error(py, &error)?))?)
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
        let node = NodeId(WireId::from_raw(node));
        self.cell.borrow_dependent().is_prohibited(node)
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
        cell: Arc::new(cell.or_else(|error| Err(design_error(py, &error)?))?),
    })
}

/// The routes with the fewest PIPs, found one at a time.
#[pyclass(frozen, module = "fasm_toolkit._native", name = "Routes")]
pub struct PyRoutes {
    cell: RoutesCell,
}

#[pymethods]
impl PyRoutes {
    fn __iter__(slf: Py<Self>) -> Py<Self> {
        slf
    }

    fn __next__<'py>(&self, py: Python<'py>) -> PyResult<Option<Bound<'py, PyTuple>>> {
        let route = self.cell.with_dependent(|_, routes| {
            py.detach(|| routes.lock().expect("no route search panicked").next())
        });
        route
            .map(|route| PyTuple::new(py, route.into_iter().map(PipId::raw)))
            .transpose()
    }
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
    let [source, sink] = [source, sink].map(|node| NodeId(WireId::from_raw(node)));
    let cell = RoutesCell::try_new(occupancy.get().cell.clone(), |cell| {
        let search = RouteSearch::new(source, sink, cell.borrow_dependent(), max_pips)?;
        let routes: Box<dyn Iterator<Item = Vec<PipId>> + Send + '_> = Box::new(search.routes());
        Ok::<_, Unroutable>(Mutex::new(routes))
    });
    let cell = cell.map_err(|unroutable| UnroutableError::new_err(unroutable.to_string()))?;
    Ok(PyRoutes { cell })
}

/// A design and the name and PIP count of each net without a driver.
type LiftedDesign<'py> = (Bound<'py, PyAny>, Vec<(String, usize)>);

/// Lift nextpnr FASM lines to a design and the nets left as plain lines.
#[pyfunction(name = "lift")]
#[pyo3(signature = (lines, *, device, name, part, version))]
pub fn lift_lines<'py>(
    lines: &Bound<'py, PyAny>,
    device: &Bound<'py, PyDevice>,
    name: &str,
    part: Option<&str>,
    version: &Bound<'py, PyAny>,
) -> PyResult<LiftedDesign<'py>> {
    let py = lines.py();
    let types = DesignTypes::load(py)?;
    let read: Vec<_> = (lines.try_iter()?)
        .map(|line| read_line(&types.lines, &line?))
        .collect::<PyResult<_>>()?;
    let version = types.read_version(version)?;
    let device = &device.get().device;
    let lifted = py.detach(|| lift(&read, device.as_ref(), name, part, version));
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
fn serve_editor(py: Python<'_>, device: Option<&Bound<'_, PyDevice>>) -> PyResult<()> {
    let device = device.map(|device| Arc::clone(&device.get().device));
    py.detach(|| fasm_lsp::serve(device))
        .map_err(|error| LanguageServerError::new_err(error.to_string()))
}

pub fn register(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add_class::<PyDevice>()?;
    module.add_class::<PyOccupancy>()?;
    module.add_class::<PyRoutes>()?;
    module.add_function(wrap_pyfunction!(compile_design, module)?)?;
    module.add_function(wrap_pyfunction!(compile_file, module)?)?;
    module.add_function(wrap_pyfunction!(load_flat_design, module)?)?;
    module.add_function(wrap_pyfunction!(write_flat_design, module)?)?;
    module.add_function(wrap_pyfunction!(route_design, module)?)?;
    module.add_function(wrap_pyfunction!(find_anchors, module)?)?;
    module.add_function(wrap_pyfunction!(find_footprint, module)?)?;
    module.add_function(wrap_pyfunction!(write_stub, module)?)?;
    module.add_function(wrap_pyfunction!(upgrade_design, module)?)?;
    module.add_function(wrap_pyfunction!(occupy_design, module)?)?;
    module.add_function(wrap_pyfunction!(find_routes, module)?)?;
    module.add_function(wrap_pyfunction!(lift_lines, module)?)?;
    module.add_function(wrap_pyfunction!(serve_editor, module)?)?;
    Ok(())
}
