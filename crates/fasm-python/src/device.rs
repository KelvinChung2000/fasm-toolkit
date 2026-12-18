use crate::convert::{LineTypes, read_feature};
use crate::design::DesignTypes;
use fasm_device::{
    Constant, DeviceError, PinDirection, PipKind, PipName, Routing, SetFeature, Sites, Target,
    Unsupported,
};
use fasm_prjxray::{LoadError, NodeId, PipId, PrjxrayDevice, SiteId, TileId, WireId};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::PyTuple;
use std::path::PathBuf;
use std::sync::Arc;

pyo3::import_exception!(fasm_toolkit.errors, DeviceDatabaseError);
pyo3::import_exception!(fasm_toolkit.errors, UnknownNameError);
pyo3::import_exception!(fasm_toolkit.errors, UndocumentedPipError);
pyo3::import_exception!(fasm_toolkit.errors, UnsupportedSiteError);

pub fn device_error(error: DeviceError) -> PyErr {
    match error {
        DeviceError::Unsupported(unsupported) => unsupported_error(unsupported),
        known => UnknownNameError::new_err(known.to_string()),
    }
}

fn unsupported_error(error: Unsupported) -> PyErr {
    match error {
        Unsupported::UndocumentedPip { .. } => UndocumentedPipError::new_err(error.to_string()),
        other => UnsupportedSiteError::new_err(other.to_string()),
    }
}

fn load_error(error: LoadError) -> PyErr {
    match error {
        LoadError::Io { source, .. } => source.into(),
        LoadError::UnknownPart { .. } => UnknownNameError::new_err(error.to_string()),
        other => DeviceDatabaseError::new_err(other.to_string()),
    }
}

/// The Python device classes and enum members.
pub struct DeviceTypes<'py> {
    pub design: DesignTypes<'py>,
    tile_feature: Bound<'py, PyAny>,
    site_feature: Bound<'py, PyAny>,
    site_pin: Bound<'py, PyAny>,
    pip_name: Bound<'py, PyAny>,
    kinds: [Bound<'py, PyAny>; 5],
    directions: [Bound<'py, PyAny>; 2],
}

impl<'py> DeviceTypes<'py> {
    pub fn load(py: Python<'py>) -> PyResult<Self> {
        let device = py.import(intern!(py, "fasm_toolkit.device"))?;
        let kind = device.getattr(intern!(py, "PipKind"))?;
        let direction = device.getattr(intern!(py, "PinDirection"))?;
        Ok(Self {
            design: DesignTypes::load(py)?,
            tile_feature: device.getattr(intern!(py, "TileFeature"))?,
            site_feature: device.getattr(intern!(py, "SiteFeature"))?,
            site_pin: device.getattr(intern!(py, "SitePin"))?,
            pip_name: device.getattr(intern!(py, "PipName"))?,
            kinds: [
                kind.getattr(intern!(py, "PROGRAMMABLE"))?,
                kind.getattr(intern!(py, "ALWAYS"))?,
                kind.getattr(intern!(py, "DEFAULT"))?,
                kind.getattr(intern!(py, "HINT"))?,
                kind.getattr(intern!(py, "UNDOCUMENTED"))?,
            ],
            directions: [
                direction.getattr(intern!(py, "INPUT"))?,
                direction.getattr(intern!(py, "OUTPUT"))?,
            ],
        })
    }

    fn lines(&self) -> &LineTypes<'py> {
        &self.design.lines
    }

    pub fn pip_name(&self, name: &PipName) -> PyResult<Bound<'py, PyAny>> {
        (self.pip_name).call1((&name.tile, &name.source, &name.destination))
    }

    fn kind(&self, kind: PipKind) -> &Bound<'py, PyAny> {
        &self.kinds[match kind {
            PipKind::Programmable => 0,
            PipKind::Always => 1,
            PipKind::Default => 2,
            PipKind::Hint => 3,
            PipKind::Undocumented => 4,
        }]
    }

    fn direction(&self, direction: PinDirection) -> &Bound<'py, PyAny> {
        &self.directions[match direction {
            PinDirection::Input => 0,
            PinDirection::Output => 1,
        }]
    }

    fn features(&self, features: &[SetFeature]) -> PyResult<Bound<'py, PyTuple>> {
        let features: Vec<_> = (features.iter())
            .map(|feature| self.lines().set_feature(feature))
            .collect::<PyResult<_>>()?;
        PyTuple::new(self.pip_name.py(), features)
    }
}

/// A 7-series device read from a Project X-Ray database.
#[pyclass(frozen, module = "fasm_toolkit._native", name = "PrjxrayDevice")]
pub struct PyPrjxrayDevice {
    pub device: Arc<PrjxrayDevice>,
}

fn ids<'py, T: Into<u64>>(py: Python<'py>, ids: Vec<T>) -> PyResult<Bound<'py, PyTuple>> {
    PyTuple::new(py, ids.into_iter().map(Into::<u64>::into))
}

#[pymethods]
impl PyPrjxrayDevice {
    /// Read ``part`` from the database at ``database``.
    #[staticmethod]
    #[pyo3(signature = (database, *, part))]
    pub fn load(py: Python<'_>, database: PathBuf, part: &str) -> PyResult<Self> {
        let device = py.detach(|| PrjxrayDevice::load(&database, part));
        Ok(Self {
            device: Arc::new(device.map_err(load_error)?),
        })
    }

    #[getter]
    fn part(&self) -> &str {
        self.device.part()
    }

    fn tile(&self, name: &str) -> PyResult<u32> {
        Ok(self.device.tile(name).map_err(device_error)?.into())
    }

    #[pyo3(signature = (*, tile, name))]
    fn wire(&self, tile: u32, name: &str) -> PyResult<u64> {
        let wire = self.device.wire(TileId::from(tile), name);
        Ok(wire.map_err(device_error)?.into())
    }

    #[pyo3(signature = (*, source, destination))]
    fn pip(&self, source: u64, destination: u64) -> PyResult<u64> {
        let pip = self
            .device
            .pip(WireId::from(source), WireId::from(destination));
        Ok(pip.map_err(device_error)?.into())
    }

    fn kind<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyAny>> {
        let kind = self.device.kind(PipId::from(pip));
        Ok(DeviceTypes::load(py)?.kind(kind).clone())
    }

    fn feature<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyAny>> {
        let feature = self.device.feature(PipId::from(pip));
        let feature = feature.map_err(unsupported_error)?;
        LineTypes::load(py)?.set_feature(&feature)
    }

    fn resolve<'py>(&self, set_feature: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = set_feature.py();
        let types = DeviceTypes::load(py)?;
        let feature = read_feature(types.lines(), set_feature)?.any_format();
        match self.device.resolve(&feature).map_err(device_error)? {
            Target::Pip(pip) => Ok(u64::from(pip).into_pyobject(py)?.into_any()),
            Target::TileFeature { tile, name } => {
                (types.tile_feature).call1((u32::from(tile), name))
            }
        }
    }

    fn endpoints(&self, pip: u64) -> (u64, u64) {
        let (source, destination) = self.device.endpoints(PipId::from(pip));
        (source.into(), destination.into())
    }

    fn node(&self, wire: u64) -> u64 {
        self.device.node(WireId::from(wire)).into()
    }

    fn downhill<'py>(&self, py: Python<'py>, node: u64) -> PyResult<Bound<'py, PyTuple>> {
        ids(py, self.device.downhill(NodeId::from(node)))
    }

    fn uphill<'py>(&self, py: Python<'py>, node: u64) -> PyResult<Bound<'py, PyTuple>> {
        ids(py, self.device.uphill(NodeId::from(node)))
    }

    fn pip_name<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyAny>> {
        DeviceTypes::load(py)?.pip_name(&self.device.pip_name(PipId::from(pip)))
    }

    fn pins<'py>(&self, py: Python<'py>, node: u64) -> PyResult<Bound<'py, PyTuple>> {
        let types = DeviceTypes::load(py)?;
        let pins: Vec<_> = (self.device.pins(NodeId::from(node)).into_iter())
            .map(|pin| {
                let direction = types.direction(pin.direction);
                (types.site_pin).call1((u32::from(pin.site), pin.name, direction))
            })
            .collect::<PyResult<_>>()?;
        PyTuple::new(py, pins)
    }

    fn tie_off<'py>(&self, py: Python<'py>, wire: u64) -> PyResult<Option<Bound<'py, PyAny>>> {
        let constant: Option<Constant> = self.device.tie_off(WireId::from(wire));
        let types = DesignTypes::load(py)?;
        Ok(constant.map(|constant| types.constant(constant).clone()))
    }

    fn site(&self, name: &str) -> PyResult<u32> {
        Ok(self.device.site(name).map_err(device_error)?.into())
    }

    fn site_name(&self, site: u32) -> String {
        self.device.site_name(SiteId::from(site)).to_owned()
    }

    fn site_type(&self, site: u32) -> String {
        self.device.site_type(SiteId::from(site)).to_owned()
    }

    #[pyo3(signature = (*, site, name))]
    fn pin(&self, site: u32, name: &str) -> PyResult<u64> {
        let wire = self.device.pin(SiteId::from(site), name);
        Ok(wire.map_err(device_error)?.into())
    }

    #[pyo3(signature = (*, site, name))]
    fn site_feature(&self, site: u32, name: &str) -> PyResult<String> {
        let feature = self.device.site_feature(SiteId::from(site), name);
        feature.map_err(unsupported_error)
    }

    fn find_site_feature<'py>(
        &self,
        py: Python<'py>,
        name: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let types = DeviceTypes::load(py)?;
        (self.device.find_site_feature(name))
            .map(|found| (types.site_feature).call1((u32::from(found.site), found.name)))
            .transpose()
    }

    fn site_through(&self, pip: u64) -> Option<u32> {
        self.device.site_through(PipId::from(pip)).map(u32::from)
    }

    fn is_clock_pip(&self, pip: u64) -> bool {
        self.device.is_clock_pip(PipId::from(pip))
    }

    fn configuration<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyTuple>> {
        let features = self.device.configuration(PipId::from(pip));
        DeviceTypes::load(py)?.features(&features.map_err(unsupported_error)?)
    }
}
