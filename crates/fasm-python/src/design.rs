use crate::FasmValidationError;
use crate::convert::{LineTypes, read_annotations, read_line};
use fasm::{
    Chain, Comment, Constant, Design, Direction, Expression, FileId, Header, Hop, Import, Imported,
    Instance, InstanceStatement, Item, LineStatement, Link, Lut, Macro, MacroItem, Net,
    NetStatement, NetStatementKind, Number, Pin, PipName, Place, Port, PortPlace, PortSlice,
    Reserve, ReserveKind, Route, RouteEnd, RouteStart, Setting, SettingValue, Span, Step, Steps,
    Value, Version, WireName,
};
use pyo3::exceptions::PyTypeError;
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyString, PyTuple};

/// The Python FASM++ classes and the members of `Version` and `Constant`.
pub struct DesignTypes<'py> {
    pub lines: LineTypes<'py>,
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
    import: Bound<'py, PyAny>,
    macro_class: Bound<'py, PyAny>,
    comment: Bound<'py, PyAny>,
    steps: Bound<'py, PyAny>,
    directions: [(Direction, Bound<'py, PyAny>); 4],
    chain: Bound<'py, PyAny>,
    port_slice: Bound<'py, PyAny>,
    reserve: Bound<'py, PyAny>,
    region: Bound<'py, PyAny>,
    port: Bound<'py, PyAny>,
    hop: Bound<'py, PyAny>,
    every_copy: Bound<'py, PyAny>,
    imported: Bound<'py, PyAny>,
    design: Bound<'py, PyAny>,
    versions: [(Version, Bound<'py, PyAny>); 2],
    gnd: Bound<'py, PyAny>,
    vcc: Bound<'py, PyAny>,
    path_link: Bound<'py, PyAny>,
    gap_link: Bound<'py, PyAny>,
}

enum ExpressionPart {
    Atom(Expression),
    Not,
    Join(fn(Box<Expression>, Box<Expression>) -> Expression),
}

/// The line and the file of a statement. One that was built in code has no line.
fn place_of(span: &Option<Span>) -> (Option<u32>, u32) {
    let file = span.as_ref().map(|span| span.file).unwrap_or_default();
    let line = span.as_ref().map(|span| span.line);
    (line.filter(|&line| line > 0), file.0)
}

pub fn unexpected(source: &Bound<'_, PyAny>, wanted: &str) -> PyErr {
    PyTypeError::new_err(format!("{source:?} is not {wanted}"))
}

impl<'py> DesignTypes<'py> {
    pub fn load(py: Python<'py>) -> PyResult<Self> {
        let design = py.import(intern!(py, "fasm_toolkit.design"))?;
        let device = py.import(intern!(py, "fasm_toolkit.device"))?;
        let constant = device.getattr(intern!(py, "Constant"))?;
        let version = design.getattr(intern!(py, "Version"))?;
        let link = design.getattr(intern!(py, "Link"))?;
        let direction = design.getattr(intern!(py, "Direction"))?;
        Ok(Self {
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
            import: design.getattr(intern!(py, "Import"))?,
            macro_class: design.getattr(intern!(py, "Macro"))?,
            comment: design.getattr(intern!(py, "Comment"))?,
            steps: design.getattr(intern!(py, "Steps"))?,
            directions: [
                (Direction::Up, direction.getattr(intern!(py, "UP"))?),
                (Direction::Down, direction.getattr(intern!(py, "DOWN"))?),
                (Direction::Left, direction.getattr(intern!(py, "LEFT"))?),
                (Direction::Right, direction.getattr(intern!(py, "RIGHT"))?),
            ],
            chain: design.getattr(intern!(py, "Chain"))?,
            port_slice: design.getattr(intern!(py, "PortSlice"))?,
            reserve: design.getattr(intern!(py, "Reserve"))?,
            region: design.getattr(intern!(py, "Region"))?,
            port: design.getattr(intern!(py, "Port"))?,
            hop: design.getattr(intern!(py, "Hop"))?,
            every_copy: design.getattr(intern!(py, "EveryCopy"))?,
            imported: design.getattr(intern!(py, "Imported"))?,
            design: design.getattr(intern!(py, "Design"))?,
            versions: [
                (Version::V1, version.getattr(intern!(py, "V1"))?),
                (Version::V2, version.getattr(intern!(py, "V2"))?),
            ],
            gnd: constant.getattr(intern!(py, "GND"))?,
            vcc: constant.getattr(intern!(py, "VCC"))?,
            path_link: link.getattr(intern!(py, "PATH"))?,
            gap_link: link.getattr(intern!(py, "GAP"))?,
        })
    }

    pub fn constant(&self, constant: Constant) -> &Bound<'py, PyAny> {
        match constant {
            Constant::Gnd => &self.gnd,
            Constant::Vcc => &self.vcc,
        }
    }

    pub fn version(&self, version: Version) -> &Bound<'py, PyAny> {
        (self.versions.iter())
            .find_map(|(known, member)| (*known == version).then_some(member))
            .expect("every version has a member")
    }

    fn tuple<T>(
        &self,
        parts: &[T],
        convert: impl Fn(&T) -> PyResult<Bound<'py, PyAny>>,
    ) -> PyResult<Bound<'py, PyTuple>> {
        let parts: Vec<_> = parts.iter().map(convert).collect::<PyResult<_>>()?;
        PyTuple::new(self.design.py(), parts)
    }

    pub fn design(&self, design: &Design) -> PyResult<Bound<'py, PyAny>> {
        let header = design.header.as_ref();
        let header = header.map(|header| self.header(header)).transpose()?;
        let items = self.tuple(&design.items, |item| self.item(item))?;
        let files = PyTuple::new(self.design.py(), &design.files)?;
        self.design.call1((header, items, files))
    }

    fn header(&self, header: &Header) -> PyResult<Bound<'py, PyAny>> {
        self.header.call1((
            self.version(header.version),
            &header.name,
            &header.part,
            &header.version_comment,
            &header.design_comment,
        ))
    }

    fn imported(&self, imported: &Imported) -> PyResult<Bound<'py, PyAny>> {
        let header = self.header(&imported.header)?;
        let items = self.tuple(&imported.items, |item| self.item(item))?;
        (self.imported).call1((header, items, &imported.prefix, imported.file.0))
    }

    fn item(&self, item: &Item) -> PyResult<Bound<'py, PyAny>> {
        match item {
            Item::Line(statement) => self.lines.line(&statement.line),
            Item::Instance(instance) => self.instance(instance),
            Item::Net(net) => self.net(net),
            Item::Import(import) => {
                let (line, file) = place_of(&import.span);
                let (path, prefix) = (&import.path, &import.prefix);
                let imported = import.imported.as_deref();
                let imported = imported.map(|file| self.imported(file)).transpose()?;
                (self.import).call1((path, prefix, &import.comment, imported, line, file))
            }
            Item::Macro(source) => {
                let items = self.tuple(&source.items, |item| self.macro_item(item))?;
                let (line, file) = place_of(&source.span);
                self.macro_class.call1((
                    &source.name,
                    &source.anchor,
                    items,
                    &source.comment,
                    &source.closing_comment,
                    line,
                    file,
                ))
            }
            Item::Chain(chain) => self.chain(chain),
            Item::Reserve(reserve) => {
                let kind = match &reserve.kind {
                    ReserveKind::Site(site) => PyString::new(self.reserve.py(), site).into_any(),
                    ReserveKind::Wire(wire) => self.wire_name(wire)?,
                    ReserveKind::Region { from, to, except } => {
                        let except = PyTuple::new(self.region.py(), except)?;
                        self.region.call1((from, to, except))?
                    }
                };
                let (line, file) = place_of(&reserve.span);
                self.reserve.call1((kind, &reserve.comment, line, file))
            }
        }
    }

    fn macro_item(&self, item: &MacroItem) -> PyResult<Bound<'py, PyAny>> {
        match item {
            MacroItem::Instance(instance) => self.instance(instance),
            MacroItem::Net(net) => self.net(net),
            MacroItem::Chain(chain) => self.chain(chain),
            MacroItem::Comment(comment) => {
                let (line, file) = place_of(&comment.span);
                self.comment.call1((&comment.text, line, file))
            }
        }
    }

    fn place(&self, place: &Place) -> PyResult<Bound<'py, PyAny>> {
        let py = self.steps.py();
        match place {
            Place::Site(site) => Ok(PyString::new(py, site).into_any()),
            Place::Sites(sites) => Ok(PyTuple::new(py, sites)?.into_any()),
            Place::Steps(steps) => (self.steps).call1((
                &steps.start,
                self.direction(steps.direction),
                steps.distance,
                steps.count,
            )),
        }
    }

    fn direction(&self, direction: Direction) -> &Bound<'py, PyAny> {
        (self.directions.iter())
            .find_map(|(known, member)| (*known == direction).then_some(member))
            .expect("every direction has a member")
    }

    fn chain(&self, chain: &Chain) -> PyResult<Bound<'py, PyAny>> {
        let slice = |ports: &PortSlice| self.port_slice.call1((&ports.name, ports.range));
        let (from, to) = (slice(&chain.from)?, slice(&chain.to)?);
        let (line, file) = place_of(&chain.span);
        (self.chain).call1((&chain.array, from, to, &chain.comment, line, file))
    }

    fn wire_name(&self, wire: &WireName) -> PyResult<Bound<'py, PyAny>> {
        self.wire_name.call1((&wire.tile, &wire.wire))
    }

    fn route_end(&self, end: &RouteEnd) -> PyResult<Bound<'py, PyAny>> {
        match end {
            RouteEnd::Pin(pin) => self.pin(pin),
            RouteEnd::EveryCopy(port) => self.every_copy.call1((&port.instance, &port.name)),
        }
    }

    fn instance(&self, instance: &Instance) -> PyResult<Bound<'py, PyAny>> {
        let statements = self.tuple(&instance.statements, |statement| match statement {
            InstanceStatement::Line(statement) => self.lines.line(&statement.line),
            InstanceStatement::Setting(setting) => self.setting(setting),
            InstanceStatement::Lut(lut) => {
                let function = self.expression(&lut.function)?;
                let (line, file) = place_of(&lut.span);
                (self.lut).call1((
                    &lut.name,
                    &lut.output,
                    function,
                    self.lines.annotations(&lut.annotations)?,
                    &lut.comment,
                    line,
                    file,
                ))
            }
        })?;
        let (line, file) = place_of(&instance.span);
        self.instance.call1((
            &instance.name,
            &instance.kind,
            self.place(&instance.place)?,
            statements,
            &instance.comment,
            &instance.closing_comment,
            line,
            file,
        ))
    }

    fn setting(&self, setting: &Setting) -> PyResult<Bound<'py, PyAny>> {
        let value = match &setting.value {
            SettingValue::Option(option) => PyString::new(self.setting.py(), option).into_any(),
            SettingValue::Number(number) => {
                let value = number.value();
                let format = self.lines.format_member(value.format);
                self.number.call1((&value.bits, format, number.width()))?
            }
        };
        let (line, file) = place_of(&setting.span);
        self.setting.call1((
            &setting.name,
            value,
            self.lines.annotations(&setting.annotations)?,
            &setting.comment,
            line,
            file,
        ))
    }

    fn expression(&self, function: &Expression) -> PyResult<Bound<'py, PyAny>> {
        let py = self.input.py();
        let mut built = Vec::new();
        for part in function.postorder() {
            let mut operand = || built.pop().expect("the operands come first");
            let part = match part {
                Expression::Constant(value) => PyBool::new(py, *value).to_owned().into_any(),
                Expression::Input(name) => self.input.call1((name,))?,
                Expression::Not(_) => self.not.call1((operand(),))?,
                Expression::And(..) | Expression::Xor(..) | Expression::Or(..) => {
                    let (right, left) = (operand(), operand());
                    let operator = match part {
                        Expression::And(..) => &self.and,
                        Expression::Xor(..) => &self.xor,
                        _ => &self.or,
                    };
                    operator.call1((left, right))?
                }
            };
            built.push(part);
        }
        Ok(built.pop().expect("a function has at least one part"))
    }

    fn net(&self, net: &Net) -> PyResult<Bound<'py, PyAny>> {
        let statements = self.tuple(&net.statements, |statement| {
            let kind = (statement.kind.as_ref())
                .map(|kind| self.net_statement_kind(kind))
                .transpose()?;
            let (line, file) = place_of(&statement.span);
            (self.net_statement).call1((kind, &statement.comment, line, file))
        })?;
        let port = (net.port.as_ref())
            .map(|port| {
                let at = match &port.at {
                    PortPlace::Wire(wire) => self.wire_name(wire)?,
                    PortPlace::Pin(pin) => self.pin(pin)?,
                };
                self.port.call1((&port.name, at))
            })
            .transpose()?;
        let (line, file) = place_of(&net.span);
        self.net.call1((
            &net.name,
            net.constant.map(|constant| self.constant(constant)),
            statements,
            &net.comment,
            &net.closing_comment,
            line,
            port,
            file,
        ))
    }

    fn net_statement_kind(&self, kind: &NetStatementKind) -> PyResult<Bound<'py, PyAny>> {
        match kind {
            NetStatementKind::Outpin(pin) => self.outpin.call1((self.pin(pin)?,)),
            NetStatementKind::Inpin(pin) => self.inpin.call1((self.pin(pin)?,)),
            NetStatementKind::Pip(pip) => {
                self.pip_name
                    .call1((&pip.tile, &pip.source, &pip.destination))
            }
            NetStatementKind::Route(route) => {
                let start = match &route.start {
                    RouteStart::Pin(pin) => self.pin(pin)?,
                    RouteStart::Wire(wire) => self.wire_name(wire)?,
                    RouteStart::Constant(constant) => self.constant(*constant).clone(),
                };
                let hops = self.tuple(&route.hops, |Hop { link, step }| {
                    let step = match step {
                        Step::Pin(pin) => self.pin(pin)?,
                        Step::Wire { tile, wire } => self.wire_step.call1((tile, wire))?,
                        Step::Through { site, entry, exit } => {
                            self.through.call1((site, entry, exit))?
                        }
                        Step::Ends(ends) => self.tuple(ends, |end| self.route_end(end))?.into_any(),
                    };
                    self.hop.call1((step, self.link(*link)))
                })?;
                self.route.call1((start, hops))
            }
        }
    }

    fn pin(&self, pin: &Pin) -> PyResult<Bound<'py, PyAny>> {
        self.pin.call1((&pin.instance, &pin.name))
    }

    fn link(&self, link: Link) -> &Bound<'py, PyAny> {
        match link {
            Link::Path => &self.path_link,
            Link::Gap => &self.gap_link,
        }
    }

    pub fn read_design(&self, source: &Bound<'py, PyAny>) -> PyResult<Design> {
        let py = source.py();
        let header: Option<Bound<'py, PyAny>> = source.getattr(intern!(py, "header"))?.extract()?;
        Ok(Design {
            header: header.map(|header| self.read_header(&header)).transpose()?,
            items: read_all(source, intern!(py, "items"), |item| self.read_item(item))?,
            files: source.getattr(intern!(py, "files"))?.extract()?,
            copies: Vec::new(),
        })
    }

    pub fn read_version(&self, member: &Bound<'py, PyAny>) -> PyResult<Version> {
        (self.versions.iter())
            .find_map(|(version, known)| known.is(member).then_some(*version))
            .ok_or_else(|| unexpected(member, "a Version"))
    }

    fn read_header(&self, source: &Bound<'py, PyAny>) -> PyResult<Header> {
        let py = source.py();
        Ok(Header {
            version: self.read_version(&source.getattr(intern!(py, "version"))?)?,
            name: source.getattr(intern!(py, "name"))?.extract()?,
            part: source.getattr(intern!(py, "part"))?.extract()?,
            version_comment: source.getattr(intern!(py, "version_comment"))?.extract()?,
            design_comment: source.getattr(intern!(py, "design_comment"))?.extract()?,
            span: None,
        })
    }

    fn read_imported(&self, source: &Bound<'py, PyAny>) -> PyResult<Imported> {
        let py = source.py();
        Ok(Imported {
            header: self.read_header(&source.getattr(intern!(py, "header"))?)?,
            items: read_all(source, intern!(py, "items"), |item| self.read_item(item))?,
            file: read_file(source)?,
            prefix: source.getattr(intern!(py, "prefix"))?.extract()?,
        })
    }

    fn read_item(&self, source: &Bound<'py, PyAny>) -> PyResult<Item> {
        if source.is_instance(&self.instance)? {
            return Ok(Item::Instance(self.read_instance(source)?));
        }
        if source.is_instance(&self.net)? {
            return Ok(Item::Net(self.read_net(source)?));
        }
        if source.is_instance(&self.import)? {
            let py = source.py();
            let imported: Option<Bound<'py, PyAny>> =
                source.getattr(intern!(py, "imported"))?.extract()?;
            return Ok(Item::Import(Import {
                path: source.getattr(intern!(py, "path"))?.extract()?,
                prefix: source.getattr(intern!(py, "prefix"))?.extract()?,
                comment: source.getattr(intern!(py, "comment"))?.extract()?,
                imported: (imported.map(|file| self.read_imported(&file)).transpose()?)
                    .map(Box::new),
                span: read_span(source)?,
            }));
        }
        if source.is_instance(&self.macro_class)? {
            return Ok(Item::Macro(self.read_macro(source)?));
        }
        if source.is_instance(&self.chain)? {
            return Ok(Item::Chain(read_chain(source)?));
        }
        if source.is_instance(&self.reserve)? {
            return Ok(Item::Reserve(self.read_reserve(source)?));
        }
        Ok(Item::Line(self.read_line_statement(source)?))
    }

    fn read_macro(&self, source: &Bound<'py, PyAny>) -> PyResult<Macro> {
        let py = source.py();
        Ok(Macro {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            anchor: source.getattr(intern!(py, "anchor"))?.extract()?,
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            items: read_all(source, intern!(py, "items"), |item| {
                self.read_macro_item(item)
            })?,
            closing_comment: source.getattr(intern!(py, "closing_comment"))?.extract()?,
            span: read_span(source)?,
        })
    }

    fn read_macro_item(&self, source: &Bound<'py, PyAny>) -> PyResult<MacroItem> {
        if source.is_instance(&self.instance)? {
            return Ok(MacroItem::Instance(self.read_instance(source)?));
        }
        if source.is_instance(&self.net)? {
            return Ok(MacroItem::Net(self.read_net(source)?));
        }
        if source.is_instance(&self.chain)? {
            return Ok(MacroItem::Chain(read_chain(source)?));
        }
        if source.is_instance(&self.comment)? {
            return Ok(MacroItem::Comment(Comment {
                text: source.getattr(intern!(source.py(), "text"))?.extract()?,
                span: read_span(source)?,
            }));
        }
        Err(unexpected(source, "an Instance, Net, Chain or Comment"))
    }

    fn read_reserve(&self, source: &Bound<'py, PyAny>) -> PyResult<Reserve> {
        let py = source.py();
        let kind = source.getattr(intern!(py, "kind"))?;
        let kind = if let Ok(site) = kind.cast::<PyString>() {
            ReserveKind::Site(site.extract()?)
        } else if kind.is_instance(&self.wire_name)? {
            ReserveKind::Wire(read_wire_name(&kind)?)
        } else if kind.is_instance(&self.region)? {
            ReserveKind::Region {
                from: kind.getattr(intern!(py, "first"))?.extract()?,
                to: kind.getattr(intern!(py, "last"))?.extract()?,
                except: kind.getattr(intern!(py, "except_wires"))?.extract()?,
            }
        } else {
            return Err(unexpected(&kind, "a str, WireName or Region"));
        };
        Ok(Reserve {
            kind,
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            span: read_span(source)?,
        })
    }

    fn read_line_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<LineStatement> {
        read_line(&self.lines, source).map(LineStatement::from)
    }

    fn read_instance(&self, source: &Bound<'py, PyAny>) -> PyResult<Instance> {
        let py = source.py();
        Ok(Instance {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            kind: source.getattr(intern!(py, "kind"))?.extract()?,
            place: self.read_place(&source.getattr(intern!(py, "place"))?)?,
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            statements: read_all(source, intern!(py, "statements"), |statement| {
                self.read_instance_statement(statement)
            })?,
            closing_comment: source.getattr(intern!(py, "closing_comment"))?.extract()?,
            span: read_span(source)?,
        })
    }

    fn read_place(&self, source: &Bound<'py, PyAny>) -> PyResult<Place> {
        let py = source.py();
        if let Ok(site) = source.cast::<PyString>() {
            return Ok(Place::Site(site.extract()?));
        }
        if source.is_instance(&self.steps)? {
            let direction = source.getattr(intern!(py, "direction"))?;
            return Ok(Place::Steps(Steps {
                count: source.getattr(intern!(py, "count"))?.extract()?,
                direction: (self.directions.iter())
                    .find_map(|(known, member)| member.is(&direction).then_some(*known))
                    .ok_or_else(|| unexpected(&direction, "a Direction"))?,
                distance: source.getattr(intern!(py, "distance"))?.extract()?,
                start: source.getattr(intern!(py, "start"))?.extract()?,
            }));
        }
        if let Ok(sites) = source.cast::<PyTuple>() {
            return Ok(Place::Sites(sites.extract()?));
        }
        Err(unexpected(source, "a str, a tuple of str or Steps"))
    }

    fn read_instance_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<InstanceStatement> {
        let py = source.py();
        if source.is_instance(&self.setting)? {
            return Ok(InstanceStatement::Setting(Setting {
                name: source.getattr(intern!(py, "name"))?.extract()?,
                value: self.read_setting_value(&source.getattr(intern!(py, "value"))?)?,
                annotations: read_annotations(
                    source.getattr(intern!(py, "annotations"))?.extract()?,
                )?,
                comment: source.getattr(intern!(py, "comment"))?.extract()?,
                span: read_span(source)?,
            }));
        }
        if source.is_instance(&self.lut)? {
            return Ok(InstanceStatement::Lut(Lut {
                name: source.getattr(intern!(py, "name"))?.extract()?,
                output: source.getattr(intern!(py, "output"))?.extract()?,
                function: self.read_expression(&source.getattr(intern!(py, "function"))?)?,
                annotations: read_annotations(
                    source.getattr(intern!(py, "annotations"))?.extract()?,
                )?,
                comment: source.getattr(intern!(py, "comment"))?.extract()?,
                span: read_span(source)?,
            }));
        }
        Ok(InstanceStatement::Line(self.read_line_statement(source)?))
    }

    fn read_setting_value(&self, source: &Bound<'py, PyAny>) -> PyResult<SettingValue> {
        let py = source.py();
        if let Ok(option) = source.cast::<PyString>() {
            return Ok(SettingValue::Option(option.extract()?));
        }
        if !source.is_instance(&self.number)? {
            return Err(unexpected(source, "a str or a Number"));
        }
        let format = source.getattr(intern!(py, "value_format"))?;
        let value = Value {
            bits: source.getattr(intern!(py, "value"))?.extract()?,
            format: self.lines.read_format(&format)?,
        };
        Number::new(value, source.getattr(intern!(py, "width"))?.extract()?)
            .map(SettingValue::Number)
            .map_err(|error| FasmValidationError::new_err(error.to_string()))
    }

    fn read_expression(&self, source: &Bound<'py, PyAny>) -> PyResult<Expression> {
        let mut parts = Vec::new();
        let mut pending = vec![source.clone()];
        while let Some(part) = pending.pop() {
            let (part, operands) = self.read_expression_part(&part)?;
            parts.push(part);
            pending.extend(operands);
        }
        let mut read = Vec::new();
        for part in parts.into_iter().rev() {
            let mut operand = || Box::new(read.pop().expect("the operands come first"));
            let part = match part {
                ExpressionPart::Atom(atom) => atom,
                ExpressionPart::Not => Expression::Not(operand()),
                ExpressionPart::Join(join) => {
                    let right = operand();
                    join(operand(), right)
                }
            };
            read.push(part);
        }
        Ok(read.pop().expect("a function has at least one part"))
    }

    /// One part of an expression and its operands, the left one first.
    fn read_expression_part(
        &self,
        source: &Bound<'py, PyAny>,
    ) -> PyResult<(ExpressionPart, Vec<Bound<'py, PyAny>>)> {
        let py = source.py();
        if let Ok(value) = source.cast::<PyBool>() {
            let atom = Expression::Constant(value.is_true());
            return Ok((ExpressionPart::Atom(atom), Vec::new()));
        }
        if source.is_instance(&self.input)? {
            let atom = Expression::Input(source.getattr(intern!(py, "name"))?.extract()?);
            return Ok((ExpressionPart::Atom(atom), Vec::new()));
        }
        if source.is_instance(&self.not)? {
            let operand = source.getattr(intern!(py, "operand"))?;
            return Ok((ExpressionPart::Not, vec![operand]));
        }
        let operators = [
            (&self.and, Expression::And as fn(_, _) -> _),
            (&self.xor, Expression::Xor),
            (&self.or, Expression::Or),
        ];
        for (class, join) in operators {
            if source.is_instance(class)? {
                let left = source.getattr(intern!(py, "left"))?;
                let right = source.getattr(intern!(py, "right"))?;
                return Ok((ExpressionPart::Join(join), vec![left, right]));
            }
        }
        Err(unexpected(source, "an expression"))
    }

    fn read_constant(&self, source: &Bound<'py, PyAny>) -> Option<Constant> {
        [Constant::Gnd, Constant::Vcc]
            .into_iter()
            .find(|&constant| self.constant(constant).is(source))
    }

    fn read_net(&self, source: &Bound<'py, PyAny>) -> PyResult<Net> {
        let py = source.py();
        let constant: Option<Bound<'py, PyAny>> =
            source.getattr(intern!(py, "constant"))?.extract()?;
        let constant = constant
            .map(|member| {
                self.read_constant(&member)
                    .ok_or_else(|| unexpected(&member, "a Constant"))
            })
            .transpose()?;
        let port: Option<Bound<'py, PyAny>> = source.getattr(intern!(py, "port"))?.extract()?;
        Ok(Net {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            constant,
            port: port.map(|port| self.read_port(&port)).transpose()?,
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            statements: read_all(source, intern!(py, "statements"), |statement| {
                self.read_net_statement(statement)
            })?,
            closing_comment: source.getattr(intern!(py, "closing_comment"))?.extract()?,
            span: read_span(source)?,
        })
    }

    fn read_port(&self, source: &Bound<'py, PyAny>) -> PyResult<Port> {
        let py = source.py();
        let at = source.getattr(intern!(py, "at"))?;
        let at = if at.is_instance(&self.wire_name)? {
            PortPlace::Wire(read_wire_name(&at)?)
        } else if at.is_instance(&self.pin)? {
            PortPlace::Pin(read_pin(&at)?)
        } else {
            return Err(unexpected(&at, "a WireName or Pin"));
        };
        Ok(Port {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            at,
        })
    }

    fn read_net_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<NetStatement> {
        let py = source.py();
        let kind: Option<Bound<'py, PyAny>> = source.getattr(intern!(py, "kind"))?.extract()?;
        Ok(NetStatement {
            kind: kind
                .map(|kind| self.read_net_statement_kind(&kind))
                .transpose()?,
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            span: read_span(source)?,
        })
    }

    fn read_net_statement_kind(&self, source: &Bound<'py, PyAny>) -> PyResult<NetStatementKind> {
        let py = source.py();
        if source.is_instance(&self.pip_name)? {
            return Ok(NetStatementKind::Pip(PipName {
                tile: source.getattr(intern!(py, "tile"))?.extract()?,
                source: source.getattr(intern!(py, "source"))?.extract()?,
                destination: source.getattr(intern!(py, "destination"))?.extract()?,
            }));
        }
        let pin = || read_pin(&source.getattr(intern!(py, "pin"))?);
        if source.is_instance(&self.outpin)? {
            return Ok(NetStatementKind::Outpin(pin()?));
        }
        if source.is_instance(&self.inpin)? {
            return Ok(NetStatementKind::Inpin(pin()?));
        }
        if source.is_instance(&self.route)? {
            return Ok(NetStatementKind::Route(Route {
                start: self.read_route_start(&source.getattr(intern!(py, "start"))?)?,
                hops: read_all(source, intern!(py, "hops"), |hop| self.read_hop(hop))?,
            }));
        }
        Err(unexpected(source, "an Outpin, Inpin, PipName or Route"))
    }

    fn read_route_start(&self, source: &Bound<'py, PyAny>) -> PyResult<RouteStart> {
        if let Some(constant) = self.read_constant(source) {
            return Ok(RouteStart::Constant(constant));
        }
        if source.is_instance(&self.pin)? {
            return Ok(RouteStart::Pin(read_pin(source)?));
        }
        if source.is_instance(&self.wire_name)? {
            return Ok(RouteStart::Wire(read_wire_name(source)?));
        }
        Err(unexpected(source, "a Pin, WireName or Constant"))
    }

    fn read_route_end(&self, source: &Bound<'py, PyAny>) -> PyResult<RouteEnd> {
        let py = source.py();
        if source.is_instance(&self.every_copy)? {
            return Ok(RouteEnd::EveryCopy(Pin {
                instance: source.getattr(intern!(py, "array"))?.extract()?,
                name: source.getattr(intern!(py, "port"))?.extract()?,
            }));
        }
        if source.is_instance(&self.pin)? {
            return Ok(RouteEnd::Pin(read_pin(source)?));
        }
        Err(unexpected(source, "a Pin or EveryCopy"))
    }

    fn read_hop(&self, source: &Bound<'py, PyAny>) -> PyResult<Hop> {
        let py = source.py();
        let member = source.getattr(intern!(py, "link"))?;
        let link = ([Link::Path, Link::Gap].into_iter())
            .find(|&link| self.link(link).is(&member))
            .ok_or_else(|| unexpected(&member, "a Link"))?;
        let step = self.read_step(&source.getattr(intern!(py, "step"))?)?;
        Ok(Hop { link, step })
    }

    fn read_step(&self, source: &Bound<'py, PyAny>) -> PyResult<Step> {
        let py = source.py();
        if source.is_instance(&self.pin)? {
            return Ok(Step::Pin(read_pin(source)?));
        }
        if source.is_instance(&self.wire_step)? {
            return Ok(Step::Wire {
                tile: source.getattr(intern!(py, "tile"))?.extract()?,
                wire: source.getattr(intern!(py, "wire"))?.extract()?,
            });
        }
        if source.is_instance(&self.through)? {
            return Ok(Step::Through {
                site: source.getattr(intern!(py, "site"))?.extract()?,
                entry: source.getattr(intern!(py, "entry"))?.extract()?,
                exit: source.getattr(intern!(py, "exit"))?.extract()?,
            });
        }
        if let Ok(ends) = source.cast::<PyTuple>() {
            let ends = (ends.iter()).map(|end| self.read_route_end(&end));
            return Ok(Step::Ends(ends.collect::<PyResult<_>>()?));
        }
        Err(unexpected(
            source,
            "a Pin, WireStep, Through or tuple of ends",
        ))
    }
}

fn read_all<'py, T>(
    source: &Bound<'py, PyAny>,
    name: &Bound<'py, PyString>,
    read: impl Fn(&Bound<'py, PyAny>) -> PyResult<T>,
) -> PyResult<Vec<T>> {
    (source.getattr(name)?.try_iter()?)
        .map(|part| read(&part?))
        .collect()
}

fn read_pin(source: &Bound<'_, PyAny>) -> PyResult<Pin> {
    let py = source.py();
    Ok(Pin {
        instance: source.getattr(intern!(py, "instance"))?.extract()?,
        name: source.getattr(intern!(py, "name"))?.extract()?,
    })
}

fn read_wire_name(source: &Bound<'_, PyAny>) -> PyResult<WireName> {
    let py = source.py();
    Ok(WireName {
        tile: source.getattr(intern!(py, "tile"))?.extract()?,
        wire: source.getattr(intern!(py, "wire"))?.extract()?,
    })
}

fn read_chain(source: &Bound<'_, PyAny>) -> PyResult<Chain> {
    let py = source.py();
    let read_slice = |ports: Bound<'_, PyAny>| -> PyResult<PortSlice> {
        Ok(PortSlice {
            name: ports.getattr(intern!(py, "name"))?.extract()?,
            range: ports.getattr(intern!(py, "range"))?.extract()?,
        })
    };
    Ok(Chain {
        array: source.getattr(intern!(py, "array"))?.extract()?,
        from: read_slice(source.getattr(intern!(py, "source"))?)?,
        to: read_slice(source.getattr(intern!(py, "destination"))?)?,
        comment: source.getattr(intern!(py, "comment"))?.extract()?,
        span: read_span(source)?,
    })
}

fn read_file(source: &Bound<'_, PyAny>) -> PyResult<FileId> {
    let file = source.getattr(intern!(source.py(), "file"))?.extract()?;
    Ok(FileId(file))
}

fn read_span(source: &Bound<'_, PyAny>) -> PyResult<Option<Span>> {
    let line: Option<u32> = source.getattr(intern!(source.py(), "line"))?.extract()?;
    line.map(|line| {
        Ok(Span {
            line,
            bytes: None,
            file: read_file(source)?,
            via: None,
        })
    })
    .transpose()
}
