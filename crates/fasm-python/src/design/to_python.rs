use super::DesignTypes;
use crate::convert::tuple;
use fasm::{
    Call, CallId, Design, Expression, FileId, Header, Hop, Instance, InstanceStatement, Item, Net,
    NetStatementKind, Pin, PipName, ProhibitKind, RouteStart, Setting, SettingValue, Span, Step,
    WireName,
};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyString, PyTuple};

/// The line, the file and the call of a statement. One that was built in code has no line.
fn place_of(span: &Option<Span>) -> (Option<u32>, u32, Option<usize>) {
    match span {
        None => (None, FileId::MAIN.0, None),
        Some(span) => (Some(span.line), span.file.0, span.via.map(CallId::index)),
    }
}

impl<'py> DesignTypes<'py> {
    pub fn design(&self, design: &Design) -> PyResult<Bound<'py, PyAny>> {
        let header = design.header.as_ref();
        let header = header.map(|header| self.header(header)).transpose()?;
        let items = tuple(self.py, &design.items, |item| self.item(item))?;
        let files = PyTuple::new(self.py, &design.files)?;
        let calls = tuple(self.py, &design.calls, |Call { text, span }| {
            let (line, file, call) = place_of(span);
            self.call.call1((text, line, file, call))
        })?;
        self.design.call1((header, items, files, calls))
    }

    fn header(&self, header: &Header) -> PyResult<Bound<'py, PyAny>> {
        self.header.call1((
            self.versions.member(self.py, header.version),
            &header.name,
            &header.part,
            &header.version_comment,
            &header.design_comment,
        ))
    }

    fn item(&self, item: &Item) -> PyResult<Bound<'py, PyAny>> {
        match item {
            Item::Line(statement) => self.lines.line(self.py, &statement.line),
            Item::Instance(instance) => self.instance(instance),
            Item::Net(net) => self.net(net),
            Item::Prohibit(prohibit) => {
                let kind = match &prohibit.kind {
                    ProhibitKind::Bel(bel) => PyString::new(self.py, bel).into_any(),
                    ProhibitKind::Wire(wire) => self.wire_name(wire)?,
                    ProhibitKind::Pip(pip) => self.pip_name(pip)?,
                    ProhibitKind::Region { from, to } => self.region.call1((from, to))?,
                };
                let (line, file, call) = place_of(&prohibit.span);
                self.prohibit.call1((kind, line, file, call))
            }
        }
    }

    pub fn pip_name(&self, pip: &PipName) -> PyResult<Bound<'py, PyAny>> {
        (self.pip_name).call1((&pip.tile, &pip.source, &pip.destination))
    }

    fn wire_name(&self, wire: &WireName) -> PyResult<Bound<'py, PyAny>> {
        self.wire_name.call1((&wire.tile, &wire.wire))
    }

    fn instance(&self, instance: &Instance) -> PyResult<Bound<'py, PyAny>> {
        let statements = tuple(self.py, &instance.statements, |statement| match statement {
            InstanceStatement::Line(statement) => self.lines.line(self.py, &statement.line),
            InstanceStatement::Setting(setting) => self.setting(setting),
            InstanceStatement::Lut(lut) => {
                let function = self.expression(&lut.function)?;
                let (line, file, call) = place_of(&lut.span);
                (self.lut).call1((
                    &lut.name,
                    &lut.output,
                    function,
                    self.lines.annotations(self.py, &lut.annotations)?,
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
            &instance.site,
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
            SettingValue::Option(option) => PyString::new(self.py, option).into_any(),
            SettingValue::Number(number) => {
                let value = number.value();
                let format = self.lines.formats.member(self.py, value.format);
                self.number.call1((&value.bits, format, number.width()))?
            }
        };
        let (line, file, call) = place_of(&setting.span);
        self.setting.call1((
            &setting.name,
            value,
            self.lines.annotations(self.py, &setting.annotations)?,
            &setting.comment,
            line,
            file,
            call,
        ))
    }

    fn expression(&self, function: &Expression) -> PyResult<Bound<'py, PyAny>> {
        let mut built = Vec::new();
        for part in function.postorder() {
            let mut operand = || built.pop().expect("the operands come first");
            let part = match part {
                Expression::Constant(value) => PyBool::new(self.py, *value).to_owned().into_any(),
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
        let statements = tuple(self.py, &net.statements, |statement| {
            let kind = (statement.kind.as_ref())
                .map(|kind| self.net_statement_kind(kind))
                .transpose()?;
            let (line, file, call) = place_of(&statement.span);
            (self.net_statement).call1((kind, &statement.comment, line, file, call))
        })?;
        let (line, file, call) = place_of(&net.span);
        self.net.call1((
            &net.name,
            (net.constant).map(|constant| self.constants.member(self.py, constant)),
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
                    RouteStart::Constant(constant) => {
                        self.constants.member(self.py, *constant).clone()
                    }
                };
                let hops = tuple(self.py, &route.hops, |Hop { link, step }| {
                    let step = match step {
                        Step::Pin(pin) => self.pin(pin)?,
                        Step::Wire { tile, wire } => self.wire_step.call1((tile, wire))?,
                        Step::Through { site, entry, exit } => {
                            self.through.call1((site, entry, exit))?
                        }
                    };
                    self.hop.call1((step, self.links.member(self.py, *link)))
                })?;
                self.route.call1((start, hops))
            }
        }
    }

    fn pin(&self, pin: &Pin) -> PyResult<Bound<'py, PyAny>> {
        self.pin.call1((&pin.instance, &pin.name))
    }
}
