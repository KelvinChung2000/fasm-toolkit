use crate::convert::{LineTypes, read_line};
use fasm::{Constant, Design, Driver, Header, Instance, Item, Net, Pin, Pip, PipName, Span};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::PyTuple;

/// The Python FASM++ classes and the members of `Constant`.
pub struct DesignTypes<'py> {
    pub lines: LineTypes<'py>,
    header: Bound<'py, PyAny>,
    instance: Bound<'py, PyAny>,
    pin: Bound<'py, PyAny>,
    pip: Bound<'py, PyAny>,
    net: Bound<'py, PyAny>,
    design: Bound<'py, PyAny>,
    gnd: Bound<'py, PyAny>,
    vcc: Bound<'py, PyAny>,
}

fn line_of(span: &Option<Span>) -> Option<usize> {
    span.as_ref().map(|span| span.line)
}

fn span_at(line: Option<usize>) -> Option<Span> {
    line.map(|line| Span { line, bytes: None })
}

impl<'py> DesignTypes<'py> {
    pub fn load(py: Python<'py>) -> PyResult<Self> {
        let design = py.import(intern!(py, "fasm_toolkit.design"))?;
        let device = py.import(intern!(py, "fasm_toolkit.device"))?;
        let constant = device.getattr(intern!(py, "Constant"))?;
        Ok(Self {
            lines: LineTypes::load(py)?,
            header: design.getattr(intern!(py, "Header"))?,
            instance: design.getattr(intern!(py, "Instance"))?,
            pin: design.getattr(intern!(py, "Pin"))?,
            pip: design.getattr(intern!(py, "Pip"))?,
            net: design.getattr(intern!(py, "Net"))?,
            design: design.getattr(intern!(py, "Design"))?,
            gnd: constant.getattr(intern!(py, "GND"))?,
            vcc: constant.getattr(intern!(py, "VCC"))?,
        })
    }

    pub fn constant(&self, constant: Constant) -> &Bound<'py, PyAny> {
        match constant {
            Constant::Gnd => &self.gnd,
            Constant::Vcc => &self.vcc,
        }
    }

    pub fn design(&self, design: &Design) -> PyResult<Bound<'py, PyAny>> {
        let header = design
            .header
            .as_ref()
            .map(|header| self.header.call1((&header.name, &header.part)))
            .transpose()?;
        let items: Vec<_> = design
            .items
            .iter()
            .map(|item| self.item(item))
            .collect::<PyResult<_>>()?;
        let items = PyTuple::new(self.design.py(), items)?;
        self.design.call1((header, items))
    }

    fn item(&self, item: &Item) -> PyResult<Bound<'py, PyAny>> {
        match item {
            Item::Line(line) => self.lines.line(line),
            Item::Instance(instance) => {
                let lines: Vec<_> = (instance.lines.iter())
                    .map(|line| self.lines.line(line))
                    .collect::<PyResult<_>>()?;
                self.instance.call1((
                    &instance.name,
                    &instance.site_type,
                    &instance.site,
                    PyTuple::new(self.instance.py(), lines)?,
                    line_of(&instance.span),
                ))
            }
            Item::Net(net) => self.net(net),
        }
    }

    fn net(&self, net: &Net) -> PyResult<Bound<'py, PyAny>> {
        let py = self.net.py();
        let source = match &net.driver {
            Driver::Pin(pin) => self.pin(pin)?,
            Driver::Constant(constant) => self.constant(*constant).clone(),
        };
        let sinks: Vec<_> = net
            .sinks
            .iter()
            .map(|pin| self.pin(pin))
            .collect::<PyResult<_>>()?;
        let pips: Vec<_> = (net.pips.iter())
            .map(|pip| {
                let PipName {
                    tile,
                    source,
                    destination,
                } = &pip.name;
                self.pip
                    .call1((tile, source, destination, line_of(&pip.span)))
            })
            .collect::<PyResult<_>>()?;
        self.net.call1((
            &net.name,
            source,
            PyTuple::new(py, sinks)?,
            PyTuple::new(py, pips)?,
            line_of(&net.span),
        ))
    }

    fn pin(&self, pin: &Pin) -> PyResult<Bound<'py, PyAny>> {
        self.pin
            .call1((&pin.instance, &pin.name, line_of(&pin.span)))
    }

    pub fn read_design(&self, source: &Bound<'py, PyAny>) -> PyResult<Design> {
        let py = source.py();
        let header = source.getattr(intern!(py, "header"))?;
        let header = if header.is_none() {
            None
        } else {
            Some(Header {
                name: header.getattr(intern!(py, "name"))?.extract()?,
                part: header.getattr(intern!(py, "part"))?.extract()?,
            })
        };
        let items = (source.getattr(intern!(py, "items"))?.try_iter()?)
            .map(|item| self.read_item(&item?))
            .collect::<PyResult<_>>()?;
        Ok(Design { header, items })
    }

    fn read_item(&self, source: &Bound<'py, PyAny>) -> PyResult<Item> {
        let py = source.py();
        if source.is_instance(&self.instance)? {
            let lines = (source.getattr(intern!(py, "lines"))?.try_iter()?)
                .map(|line| read_line(&self.lines, &line?))
                .collect::<PyResult<_>>()?;
            return Ok(Item::Instance(Instance {
                name: source.getattr(intern!(py, "name"))?.extract()?,
                site_type: source.getattr(intern!(py, "site_type"))?.extract()?,
                site: source.getattr(intern!(py, "site"))?.extract()?,
                lines,
                span: read_span(source)?,
            }));
        }
        if source.is_instance(&self.net)? {
            return Ok(Item::Net(self.read_net(source)?));
        }
        Ok(Item::Line(read_line(&self.lines, source)?))
    }

    fn read_net(&self, source: &Bound<'py, PyAny>) -> PyResult<Net> {
        let py = source.py();
        let driver = source.getattr(intern!(py, "source"))?;
        let driver = if driver.is(&self.gnd) {
            Driver::Constant(Constant::Gnd)
        } else if driver.is(&self.vcc) {
            Driver::Constant(Constant::Vcc)
        } else {
            Driver::Pin(read_pin(&driver)?)
        };
        let sinks = (source.getattr(intern!(py, "sinks"))?.try_iter()?)
            .map(|pin| read_pin(&pin?))
            .collect::<PyResult<_>>()?;
        let pips = (source.getattr(intern!(py, "pips"))?.try_iter()?)
            .map(|pip| {
                let pip = pip?;
                Ok(Pip {
                    name: PipName {
                        tile: pip.getattr(intern!(py, "tile"))?.extract()?,
                        source: pip.getattr(intern!(py, "source"))?.extract()?,
                        destination: pip.getattr(intern!(py, "destination"))?.extract()?,
                    },
                    span: read_span(&pip)?,
                })
            })
            .collect::<PyResult<_>>()?;
        Ok(Net {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            driver,
            sinks,
            pips,
            span: read_span(source)?,
        })
    }
}

fn read_pin(source: &Bound<'_, PyAny>) -> PyResult<Pin> {
    let py = source.py();
    Ok(Pin {
        instance: source.getattr(intern!(py, "instance"))?.extract()?,
        name: source.getattr(intern!(py, "name"))?.extract()?,
        span: read_span(source)?,
    })
}

fn read_span(source: &Bound<'_, PyAny>) -> PyResult<Option<Span>> {
    Ok(span_at(
        source.getattr(intern!(source.py(), "line"))?.extract()?,
    ))
}
