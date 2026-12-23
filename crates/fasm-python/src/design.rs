use crate::FasmValidationError;
use crate::convert::{LineTypes, read_annotations, read_line};
use fasm::{
    Constant, CopyId, Design, Expression, FileId, Header, Hop, Instance, InstanceStatement, Item,
    LineStatement, Link, Lut, Net, NetStatement, NetStatementKind, Number, Pin, PipName, Place,
    PlacedCopy, Prohibit, ProhibitKind, Route, RouteStart, Setting, SettingValue, Span, Step,
    Value, Version, WireName,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::intern;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyString, PyTuple};
use std::cell::Cell;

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
    prohibit: Bound<'py, PyAny>,
    region: Bound<'py, PyAny>,
    hop: Bound<'py, PyAny>,
    call: Bound<'py, PyAny>,
    design: Bound<'py, PyAny>,
    versions: [(Version, Bound<'py, PyAny>); 2],
    gnd: Bound<'py, PyAny>,
    vcc: Bound<'py, PyAny>,
    path_link: Bound<'py, PyAny>,
    gap_link: Bound<'py, PyAny>,
    /// The number of calls that the design has so far, while it is read.
    calls: Cell<usize>,
}

const FLAT: &str = "the device layer gives only flat designs";

/// The site of an instance.
fn site_of(instance: &Instance) -> &str {
    match &instance.place {
        Place::Site(site) => site,
        Place::Sites(_) | Place::Steps(_) => unreachable!("{FLAT}"),
    }
}

enum ExpressionPart {
    Atom(Expression),
    Not,
    Join(fn(Box<Expression>, Box<Expression>) -> Expression),
}

/// The line, the file and the call of a statement. One that was built in code has no line.
fn place_of(span: &Option<Span>) -> (Option<u32>, u32, Option<usize>) {
    match span {
        None => (None, FileId::MAIN.0, None),
        Some(span) => (Some(span.line), span.file.0, span.via.map(CopyId::index)),
    }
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
            prohibit: design.getattr(intern!(py, "Prohibit"))?,
            region: design.getattr(intern!(py, "Region"))?,
            hop: design.getattr(intern!(py, "Hop"))?,
            call: design.getattr(intern!(py, "Call"))?,
            design: design.getattr(intern!(py, "Design"))?,
            versions: [
                (Version::V1, version.getattr(intern!(py, "V1"))?),
                (Version::V2, version.getattr(intern!(py, "V2"))?),
            ],
            gnd: constant.getattr(intern!(py, "GND"))?,
            vcc: constant.getattr(intern!(py, "VCC"))?,
            path_link: link.getattr(intern!(py, "PATH"))?,
            gap_link: link.getattr(intern!(py, "GAP"))?,
            calls: Cell::new(0),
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
        let calls = self.tuple(&design.copies, |PlacedCopy { name, span }| {
            let (line, file, call) = place_of(span);
            self.call.call1((name, line, file, call))
        })?;
        self.design.call1((header, items, files, calls))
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

    fn item(&self, item: &Item) -> PyResult<Bound<'py, PyAny>> {
        match item {
            Item::Line(statement) => self.lines.line(&statement.line),
            Item::Instance(instance) => self.instance(instance),
            Item::Net(net) => self.net(net),
            Item::Prohibit(prohibit) => {
                let kind = match &prohibit.kind {
                    ProhibitKind::Bel(bel) => PyString::new(self.prohibit.py(), bel).into_any(),
                    ProhibitKind::Wire(wire) => self.wire_name(wire)?,
                    ProhibitKind::Pip(pip) => self.pip_name(pip)?,
                    ProhibitKind::Region { from, to } => self.region.call1((from, to))?,
                };
                let (line, file, call) = place_of(&prohibit.span);
                self.prohibit.call1((kind, line, file, call))
            }
            Item::Import(_) | Item::Macro(_) | Item::Reserve(_) => {
                unreachable!("{FLAT}")
            }
        }
    }

    fn pip_name(&self, pip: &PipName) -> PyResult<Bound<'py, PyAny>> {
        (self.pip_name).call1((&pip.tile, &pip.source, &pip.destination))
    }

    fn wire_name(&self, wire: &WireName) -> PyResult<Bound<'py, PyAny>> {
        self.wire_name.call1((&wire.tile, &wire.wire))
    }

    fn instance(&self, instance: &Instance) -> PyResult<Bound<'py, PyAny>> {
        let statements = self.tuple(&instance.statements, |statement| match statement {
            InstanceStatement::Line(statement) => self.lines.line(&statement.line),
            InstanceStatement::Setting(setting) => self.setting(setting),
            InstanceStatement::Lut(lut) => {
                let function = self.expression(&lut.function)?;
                let (line, file, call) = place_of(&lut.span);
                (self.lut).call1((
                    &lut.name,
                    &lut.output,
                    function,
                    self.lines.annotations(&lut.annotations)?,
                    &lut.comment,
                    line,
                    file,
                    call,
                ))
            }
        })?;
        let (line, file, call) = place_of(&instance.span);
        self.instance.call1((
            &instance.name,
            &instance.kind,
            site_of(instance),
            statements,
            &instance.comment,
            &instance.closing_comment,
            line,
            file,
            call,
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
        let (line, file, call) = place_of(&setting.span);
        self.setting.call1((
            &setting.name,
            value,
            self.lines.annotations(&setting.annotations)?,
            &setting.comment,
            line,
            file,
            call,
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
            let (line, file, call) = place_of(&statement.span);
            (self.net_statement).call1((kind, &statement.comment, line, file, call))
        })?;
        let (line, file, call) = place_of(&net.span);
        self.net.call1((
            &net.name,
            net.constant.map(|constant| self.constant(constant)),
            statements,
            &net.comment,
            &net.closing_comment,
            line,
            file,
            call,
        ))
    }

    fn net_statement_kind(&self, kind: &NetStatementKind) -> PyResult<Bound<'py, PyAny>> {
        match kind {
            NetStatementKind::Outpin(pin) => self.outpin.call1((self.pin(pin)?,)),
            NetStatementKind::Inpin(pin) => self.inpin.call1((self.pin(pin)?,)),
            NetStatementKind::Pip(pip) => self.pip_name(pip),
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
                        Step::Ends(_) => unreachable!("{FLAT}"),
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
        self.calls.set(0);
        let copies = read_all(source, intern!(py, "calls"), |call| {
            let copy = PlacedCopy {
                name: call.getattr(intern!(py, "text"))?.extract()?,
                span: self.read_span(call)?,
            };
            self.calls.update(|calls| calls + 1);
            Ok(copy)
        })?;
        Ok(Design {
            header: header.map(|header| self.read_header(&header)).transpose()?,
            items: read_all(source, intern!(py, "items"), |item| self.read_item(item))?,
            files: source.getattr(intern!(py, "files"))?.extract()?,
            copies,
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

    fn read_item(&self, source: &Bound<'py, PyAny>) -> PyResult<Item> {
        if source.is_instance(&self.instance)? {
            return Ok(Item::Instance(self.read_instance(source)?));
        }
        if source.is_instance(&self.net)? {
            return Ok(Item::Net(self.read_net(source)?));
        }
        if source.is_instance(&self.prohibit)? {
            return Ok(Item::Prohibit(self.read_prohibit(source)?));
        }
        Ok(Item::Line(self.read_line_statement(source)?))
    }

    fn read_prohibit(&self, source: &Bound<'py, PyAny>) -> PyResult<Prohibit> {
        let py = source.py();
        let kind = source.getattr(intern!(py, "kind"))?;
        let kind = if let Ok(bel) = kind.cast::<PyString>() {
            ProhibitKind::Bel(bel.extract()?)
        } else if kind.is_instance(&self.wire_name)? {
            ProhibitKind::Wire(read_wire_name(&kind)?)
        } else if kind.is_instance(&self.pip_name)? {
            ProhibitKind::Pip(read_pip_name(&kind)?)
        } else if kind.is_instance(&self.region)? {
            ProhibitKind::Region {
                from: kind.getattr(intern!(py, "first"))?.extract()?,
                to: kind.getattr(intern!(py, "last"))?.extract()?,
            }
        } else {
            return Err(unexpected(&kind, "a str, WireName, PipName or Region"));
        };
        Ok(Prohibit {
            kind,
            span: self.read_span(source)?,
        })
    }

    fn read_span(&self, source: &Bound<'py, PyAny>) -> PyResult<Option<Span>> {
        let py = source.py();
        let line: Option<u32> = source.getattr(intern!(py, "line"))?.extract()?;
        let Some(line) = line else {
            return Ok(None);
        };
        let call: Option<usize> = source.getattr(intern!(py, "call"))?.extract()?;
        if let Some(call) = call.filter(|&call| call >= self.calls.get()) {
            return Err(PyValueError::new_err(format!(
                "the design has no call {call} before {source:?}. Add it to `calls`"
            )));
        }
        Ok(Some(Span {
            line,
            bytes: None,
            file: FileId(source.getattr(intern!(py, "file"))?.extract()?),
            via: call.map(CopyId::new),
        }))
    }

    fn read_line_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<LineStatement> {
        read_line(&self.lines, source).map(LineStatement::from)
    }

    fn read_instance(&self, source: &Bound<'py, PyAny>) -> PyResult<Instance> {
        let py = source.py();
        Ok(Instance {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            kind: source.getattr(intern!(py, "kind"))?.extract()?,
            place: Place::Site(source.getattr(intern!(py, "place"))?.extract()?),
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            statements: read_all(source, intern!(py, "statements"), |statement| {
                self.read_instance_statement(statement)
            })?,
            closing_comment: source.getattr(intern!(py, "closing_comment"))?.extract()?,
            span: self.read_span(source)?,
        })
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
                span: self.read_span(source)?,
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
                span: self.read_span(source)?,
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
        Ok(Net {
            name: source.getattr(intern!(py, "name"))?.extract()?,
            constant,
            port: None,
            comment: source.getattr(intern!(py, "comment"))?.extract()?,
            statements: read_all(source, intern!(py, "statements"), |statement| {
                self.read_net_statement(statement)
            })?,
            closing_comment: source.getattr(intern!(py, "closing_comment"))?.extract()?,
            span: self.read_span(source)?,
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
            span: self.read_span(source)?,
        })
    }

    fn read_net_statement_kind(&self, source: &Bound<'py, PyAny>) -> PyResult<NetStatementKind> {
        let py = source.py();
        if source.is_instance(&self.pip_name)? {
            return Ok(NetStatementKind::Pip(read_pip_name(source)?));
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
        Err(unexpected(source, "a Pin, WireStep or Through"))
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

fn read_pip_name(source: &Bound<'_, PyAny>) -> PyResult<PipName> {
    let py = source.py();
    Ok(PipName {
        tile: source.getattr(intern!(py, "tile"))?.extract()?,
        source: source.getattr(intern!(py, "source"))?.extract()?,
        destination: source.getattr(intern!(py, "destination"))?.extract()?,
    })
}
