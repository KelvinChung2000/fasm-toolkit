use crate::convert::{LineTypes, read_feature};
use crate::design::DesignTypes;
use fasm_device::{
    ChipDbError, Device, DeviceError, Footprint, LoadError, Lut, NodeId, PinDirection, PipId,
    PipKind, PipName, SetFeature, Setting, SettingKind, SiteId, Target, TileId, Unsupported,
    WireId,
};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyDict, PyTuple};
use std::io;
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
    let message = error.to_string();
    match error {
        LoadError::ChipDb {
            source: ChipDbError::Io(source),
            ..
        } => io::Error::new(source.kind(), message).into(),
        LoadError::ChipDb { .. }
        | LoadError::NoFasmSection { .. }
        | LoadError::UnwritableName { .. } => DeviceDatabaseError::new_err(message),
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
    port_wire: Bound<'py, PyAny>,
    footprint: Bound<'py, PyAny>,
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
            port_wire: device.getattr(intern!(py, "PortWire"))?,
            footprint: device.getattr(intern!(py, "Footprint"))?,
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

    pub fn footprint(&self, footprint: &Footprint) -> PyResult<Bound<'py, PyAny>> {
        let py = self.footprint.py();
        let ports: Vec<_> = (footprint.ports.iter())
            .map(|port| {
                let direction = self.direction(port.direction);
                (self.port_wire).call1((&port.name, port.wire.raw(), direction))
            })
            .collect::<PyResult<_>>()?;
        let sites = PyTuple::new(py, footprint.sites.iter().map(|site| site.0))?;
        let pips = PyTuple::new(py, footprint.pips.iter().map(|pip| pip.raw()))?;
        (self.footprint).call1((sites, pips, PyTuple::new(py, ports)?))
    }

    fn features(&self, features: &[SetFeature]) -> PyResult<Bound<'py, PyTuple>> {
        let features: Vec<_> = (features.iter())
            .map(|feature| self.lines().set_feature(feature))
            .collect::<PyResult<_>>()?;
        PyTuple::new(self.pip_name.py(), features)
    }
}

/// Makes the Python records of the LUTs and settings of `site`, with full feature names.
struct SiteRecords<'py, 'd> {
    module: Bound<'py, PyModule>,
    device: &'d Device,
    site: SiteId,
}

impl<'py, 'd> SiteRecords<'py, 'd> {
    fn load(py: Python<'py>, device: &'d Device, site: SiteId) -> PyResult<Self> {
        Ok(Self {
            module: py.import(intern!(py, "fasm_toolkit.chipdb"))?,
            device,
            site,
        })
    }

    fn feature(&self, feature: u32) -> String {
        self.device.feature_name(self.site, feature)
    }

    fn lut(&self, lut: &Lut) -> PyResult<Bound<'py, PyAny>> {
        let py = self.module.py();
        let output_type = self.module.getattr(intern!(py, "LutOutput"))?;
        let outputs = lut.outputs.iter().map(|output| {
            let fields = PyDict::new(py);
            fields.set_item(intern!(py, "name"), &output.name)?;
            fields.set_item(intern!(py, "inputs"), PyTuple::new(py, &output.inputs)?)?;
            fields.set_item(intern!(py, "first_bit"), output.first_bit)?;
            output_type.call((), Some(&fields))
        });
        let outputs: Vec<_> = outputs.collect::<PyResult<_>>()?;
        let fields = PyDict::new(py);
        fields.set_item(intern!(py, "name"), &lut.name)?;
        fields.set_item(intern!(py, "init"), self.feature(lut.init))?;
        fields.set_item(intern!(py, "outputs"), PyTuple::new(py, outputs)?)?;
        self.module
            .getattr(intern!(py, "Lut"))?
            .call((), Some(&fields))
    }

    fn setting(&self, setting: &Setting) -> PyResult<Bound<'py, PyAny>> {
        let py = self.module.py();
        let value = match &setting.value {
            SettingKind::Word(feature) => self
                .module
                .getattr(intern!(py, "Word"))?
                .call1((self.feature(*feature),))?,
            SettingKind::Options(options) => {
                let value = PyDict::new(py);
                for (option, features) in options {
                    let features = features.iter().map(|&feature| self.feature(feature));
                    value.set_item(option, PyTuple::new(py, features.collect::<Vec<_>>())?)?;
                }
                value.into_any()
            }
        };
        let fields = PyDict::new(py);
        fields.set_item(intern!(py, "name"), &setting.name)?;
        fields.set_item(intern!(py, "value"), value)?;
        self.module
            .getattr(intern!(py, "Setting"))?
            .call((), Some(&fields))
    }
}

/// An FPGA read from a nextpnr-himbaechel chip database with FASM names.
///
/// IDs belong to the device that gave them. An unknown name raises
/// :class:`~fasm_toolkit.UnknownNameError`.
#[pyclass(frozen, module = "fasm_toolkit._native", name = "Device")]
pub struct PyDevice {
    pub device: Arc<Device>,
}

fn raw_pips(py: Python<'_>, pips: Vec<PipId>) -> PyResult<Bound<'_, PyTuple>> {
    PyTuple::new(py, pips.into_iter().map(PipId::raw))
}

fn node_id(raw: u64) -> NodeId {
    NodeId(WireId::from_raw(raw))
}

#[pymethods]
impl PyDevice {
    /// Read the chip database at ``path``.
    ///
    /// Raises :class:`~fasm_toolkit.DeviceDatabaseError` if it has no FASM names or is
    /// malformed.
    #[staticmethod]
    fn open(py: Python<'_>, path: PathBuf) -> PyResult<Self> {
        let device = py.detach(|| Device::open(&path));
        Ok(Self {
            device: Arc::new(device.map_err(load_error)?),
        })
    }

    /// The parts that the chip database serves. There is at least one.
    #[getter]
    fn parts<'py>(&self, py: Python<'py>) -> PyResult<Bound<'py, PyTuple>> {
        PyTuple::new(py, self.device.parts())
    }

    /// Return the tile called ``name``.
    fn tile(&self, name: &str) -> PyResult<u32> {
        Ok(self.device.tile(name).map_err(device_error)?.0)
    }

    /// Return the wire called ``name`` in ``tile``.
    #[pyo3(signature = (*, tile, name))]
    fn wire(&self, tile: u32, name: &str) -> PyResult<u64> {
        let wire = self.device.wire(TileId(tile), name);
        Ok(wire.map_err(device_error)?.raw())
    }

    /// Return the PIP from ``source`` to ``destination``.
    ///
    /// Each direction of a bidirectional PIP has its own ID.
    #[pyo3(signature = (*, source, destination))]
    fn pip(&self, source: u64, destination: u64) -> PyResult<u64> {
        let (source, destination) = (WireId::from_raw(source), WireId::from_raw(destination));
        let pip = self.device.pip(source, destination);
        Ok(pip.map_err(device_error)?.raw())
    }

    /// Return how ``pip`` is configured.
    fn kind<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyAny>> {
        let kind = self.device.kind(PipId::from_raw(pip));
        Ok(DeviceTypes::load(py)?.kind(kind).clone())
    }

    /// Return what ``feature`` configures. Every addressed bit must exist.
    fn resolve<'py>(&self, feature: &Bound<'py, PyAny>) -> PyResult<Bound<'py, PyAny>> {
        let py = feature.py();
        let types = DeviceTypes::load(py)?;
        let feature = read_feature(types.lines(), feature)?.any_format();
        match self.device.resolve(&feature).map_err(device_error)? {
            Target::Pip(pip) => Ok(pip.raw().into_pyobject(py)?.into_any()),
            Target::TileFeature { tile, name } => (types.tile_feature).call1((tile.0, name)),
        }
    }

    /// Return the source and destination of ``pip``.
    fn endpoints(&self, pip: u64) -> (u64, u64) {
        let (source, destination) = self.device.endpoints(PipId::from_raw(pip));
        (source.raw(), destination.raw())
    }

    /// Return the node of ``wire``. Wires joined across tiles share a node.
    fn node(&self, wire: u64) -> u64 {
        self.device.node(WireId::from_raw(wire)).0.raw()
    }

    /// Return the PIPs that ``node`` can drive, in every tile it crosses.
    fn downhill<'py>(&self, py: Python<'py>, node: u64) -> PyResult<Bound<'py, PyTuple>> {
        raw_pips(py, self.device.downhill(node_id(node)))
    }

    /// Return the PIPs that can drive ``node``, in every tile it crosses.
    fn uphill<'py>(&self, py: Python<'py>, node: u64) -> PyResult<Bound<'py, PyTuple>> {
        raw_pips(py, self.device.uphill(node_id(node)))
    }

    /// Return the tile and wires that name ``pip``.
    fn pip_name<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyAny>> {
        DeviceTypes::load(py)?.pip_name(&self.device.pip_name(PipId::from_raw(pip)))
    }

    /// Return the site pins on ``node``.
    fn pins<'py>(&self, py: Python<'py>, node: u64) -> PyResult<Bound<'py, PyTuple>> {
        let types = DeviceTypes::load(py)?;
        let pins: Vec<_> = (self.device.pins(node_id(node)).into_iter())
            .map(|pin| {
                let direction = types.direction(pin.direction);
                (types.site_pin).call1((pin.site.0, pin.name, direction))
            })
            .collect::<PyResult<_>>()?;
        PyTuple::new(py, pins)
    }

    /// Return the constant that a tie-off site drives onto ``wire``, if any.
    fn tie_off<'py>(&self, py: Python<'py>, wire: u64) -> PyResult<Option<Bound<'py, PyAny>>> {
        let constant = self.device.tie_off(WireId::from_raw(wire));
        let types = DesignTypes::load(py)?;
        Ok(constant.map(|constant| types.constant(constant).clone()))
    }

    /// Return the site called ``name``, such as ``SLICE_X64Y50``.
    fn site(&self, name: &str) -> PyResult<u32> {
        Ok(self.device.site(name).map_err(device_error)?.0)
    }

    /// Return the name of ``site``, such as ``SLICE_X64Y50``.
    fn site_name(&self, site: u32) -> &str {
        self.device.site_name(SiteId(site))
    }

    /// Return the type of ``site``, such as ``SLICEM``.
    fn site_type(&self, site: u32) -> &str {
        self.device.site_type(SiteId(site))
    }

    /// Return the wire at the pin called ``name`` of ``site``.
    #[pyo3(signature = (*, site, name))]
    fn pin(&self, site: u32, name: &str) -> PyResult<u64> {
        let wire = self.device.pin(SiteId(site), name);
        Ok(wire.map_err(device_error)?.raw())
    }

    /// Return the LUTs of ``site``. A feature has its full name.
    fn luts<'py>(&self, py: Python<'py>, site: u32) -> PyResult<Bound<'py, PyTuple>> {
        let records = SiteRecords::load(py, &self.device, SiteId(site))?;
        let luts = self.device.luts(SiteId(site)).iter();
        let luts: Vec<_> = luts.map(|lut| records.lut(lut)).collect::<PyResult<_>>()?;
        PyTuple::new(py, luts)
    }

    /// Return the LUT called ``name`` of ``site``. A feature has its full name.
    #[pyo3(signature = (*, site, name))]
    fn lut<'py>(&self, py: Python<'py>, site: u32, name: &str) -> PyResult<Bound<'py, PyAny>> {
        let lut = self.device.lut(SiteId(site), name).map_err(device_error)?;
        SiteRecords::load(py, &self.device, SiteId(site))?.lut(lut)
    }

    /// Return the settings of ``site``. A feature has its full name.
    fn settings<'py>(&self, py: Python<'py>, site: u32) -> PyResult<Bound<'py, PyTuple>> {
        let records = SiteRecords::load(py, &self.device, SiteId(site))?;
        let settings = self.device.settings(SiteId(site)).iter();
        let settings: Vec<_> = settings
            .map(|setting| records.setting(setting))
            .collect::<PyResult<_>>()?;
        PyTuple::new(py, settings)
    }

    /// Return the setting called ``name`` of ``site``. A feature has its full name.
    #[pyo3(signature = (*, site, name))]
    fn setting<'py>(&self, py: Python<'py>, site: u32, name: &str) -> PyResult<Bound<'py, PyAny>> {
        let setting = self.device.setting(SiteId(site), name);
        SiteRecords::load(py, &self.device, SiteId(site))?.setting(setting.map_err(device_error)?)
    }

    /// Return the full name of the feature that ``site`` calls ``name``.
    ///
    /// Raises :class:`~fasm_toolkit.UnsupportedSiteError` for a site type whose prefix
    /// is not known.
    #[pyo3(signature = (*, site, name))]
    fn site_feature(&self, site: u32, name: &str) -> PyResult<String> {
        let feature = self.device.site_feature(SiteId(site), name);
        feature.map_err(unsupported_error)
    }

    /// Return the site feature with the full name ``name``, if a site has it.
    fn find_site_feature<'py>(
        &self,
        py: Python<'py>,
        name: &str,
    ) -> PyResult<Option<Bound<'py, PyAny>>> {
        let types = DeviceTypes::load(py)?;
        (self.device.find_site_feature(name))
            .map(|found| (types.site_feature).call1((found.site.0, found.name)))
            .transpose()
    }

    /// Return the site that ``pip`` passes through, if any.
    fn site_through(&self, pip: u64) -> Option<u32> {
        let site = self.device.site_through(PipId::from_raw(pip))?;
        Some(site.0)
    }

    /// Return whether ``pip`` may need more than its ``configuration``,
    /// because it also needs features in other tiles.
    fn needs_other_tiles(&self, pip: u64) -> bool {
        self.device.needs_other_tiles(PipId::from_raw(pip))
    }

    /// Return the features that switch ``pip`` on. One that names ``pip`` comes first.
    ///
    /// Raises :class:`~fasm_toolkit.UndocumentedPipError` if no feature is known, and
    /// :class:`~fasm_toolkit.UnsupportedSiteError` if ``pip`` passes through a site in a
    /// way whose features are not known.
    fn configuration<'py>(&self, py: Python<'py>, pip: u64) -> PyResult<Bound<'py, PyTuple>> {
        let features = self.device.configuration(PipId::from_raw(pip));
        DeviceTypes::load(py)?.features(&features.map_err(unsupported_error)?)
    }
}
