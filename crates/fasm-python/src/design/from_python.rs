use super::DesignTypes;
use crate::FasmValidationError;
use crate::convert::{field, read_all, read_annotations, read_line, unexpected};
use fasm::{
    Call, CallId, Design, Expression, FileId, Header, Hop, Instance, InstanceStatement, Item,
    LineStatement, Lut, Net, NetStatement, NetStatementKind, Number, Pin, PipName, Prohibit,
    ProhibitKind, Route, RouteStart, Setting, SettingValue, Span, Step, Value, Version, WireName,
};
use pyo3::exceptions::PyValueError;
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyString};

enum ExpressionPart {
    Atom(Expression),
    Not,
    Join(fn(Box<Expression>, Box<Expression>) -> Expression),
}

/// Reads the parts of a design in their order.
struct Reader<'a, 'py> {
    types: &'a DesignTypes<'py>,
    /// The calls before the part, which are the ones that it can name.
    calls: Vec<Call>,
}

impl<'py> DesignTypes<'py> {
    pub fn read_design(&self, source: &Bound<'py, PyAny>) -> PyResult<Design> {
        let header: Option<Bound<'py, PyAny>> = field!(source, "header")?;
        let calls: Bound<'py, PyAny> = field!(source, "calls")?;
        let mut reader = Reader {
            types: self,
            calls: Vec::new(),
        };
        for call in calls.try_iter()? {
            let call = reader.read_call(&call?)?;
            reader.calls.push(call);
        }
        Ok(Design {
            header: header.map(|header| self.read_header(&header)).transpose()?,
            items: read_all(&field!(source, "items")?, |item| reader.read_item(item))?,
            files: field!(source, "files")?,
            calls: reader.calls,
        })
    }

    pub fn read_version(&self, source: &Bound<'py, PyAny>) -> PyResult<Version> {
        self.versions.read(source, "a Version")
    }

    fn read_header(&self, source: &Bound<'py, PyAny>) -> PyResult<Header> {
        Ok(Header {
            version: self.read_version(&field!(source, "version")?)?,
            name: field!(source, "name")?,
            part: field!(source, "part")?,
            version_comment: field!(source, "version_comment")?,
            design_comment: field!(source, "design_comment")?,
            span: None,
        })
    }
}

impl<'py> Reader<'_, 'py> {
    fn read_call(&self, source: &Bound<'py, PyAny>) -> PyResult<Call> {
        Ok(Call {
            text: field!(source, "text")?,
            span: self.read_span(source)?,
        })
    }

    fn read_item(&self, source: &Bound<'py, PyAny>) -> PyResult<Item> {
        if source.is_instance(&self.types.instance)? {
            return Ok(Item::Instance(self.read_instance(source)?));
        }
        if source.is_instance(&self.types.net)? {
            return Ok(Item::Net(self.read_net(source)?));
        }
        if source.is_instance(&self.types.prohibit)? {
            return Ok(Item::Prohibit(self.read_prohibit(source)?));
        }
        Ok(Item::Line(self.read_line_statement(source)?))
    }

    fn read_prohibit(&self, source: &Bound<'py, PyAny>) -> PyResult<Prohibit> {
        let kind: Bound<'py, PyAny> = field!(source, "kind")?;
        let kind = if let Ok(bel) = kind.cast::<PyString>() {
            ProhibitKind::Bel(bel.extract()?)
        } else if kind.is_instance(&self.types.wire_name)? {
            ProhibitKind::Wire(read_wire_name(&kind)?)
        } else if kind.is_instance(&self.types.pip_name)? {
            ProhibitKind::Pip(read_pip_name(&kind)?)
        } else if kind.is_instance(&self.types.region)? {
            ProhibitKind::Region {
                from: field!(&kind, "first")?,
                to: field!(&kind, "last")?,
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
        let line: Option<u32> = field!(source, "line")?;
        let Some(line) = line else {
            return Ok(None);
        };
        let call: Option<usize> = field!(source, "call")?;
        if let Some(call) = call.filter(|&call| call >= self.calls.len()) {
            return Err(PyValueError::new_err(format!(
                "the design has no call {call} before {source:?}. Add it to `calls`"
            )));
        }
        Ok(Some(Span {
            line,
            bytes: None,
            file: FileId(field!(source, "file")?),
            via: call.map(CallId::new),
        }))
    }

    fn read_line_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<LineStatement> {
        read_line(self.types.lines, source).map(LineStatement::from)
    }

    fn read_instance(&self, source: &Bound<'py, PyAny>) -> PyResult<Instance> {
        Ok(Instance {
            name: field!(source, "name")?,
            kind: field!(source, "kind")?,
            site: field!(source, "place")?,
            comment: field!(source, "comment")?,
            statements: read_all(&field!(source, "statements")?, |statement| {
                self.read_instance_statement(statement)
            })?,
            closing_comment: field!(source, "closing_comment")?,
            span: self.read_span(source)?,
        })
    }

    fn read_instance_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<InstanceStatement> {
        if source.is_instance(&self.types.setting)? {
            return Ok(InstanceStatement::Setting(Setting {
                name: field!(source, "name")?,
                value: self.read_setting_value(&field!(source, "value")?)?,
                annotations: read_annotations(field!(source, "annotations")?)?,
                comment: field!(source, "comment")?,
                span: self.read_span(source)?,
            }));
        }
        if source.is_instance(&self.types.lut)? {
            return Ok(InstanceStatement::Lut(Lut {
                name: field!(source, "name")?,
                output: field!(source, "output")?,
                function: self.read_expression(&field!(source, "function")?)?,
                annotations: read_annotations(field!(source, "annotations")?)?,
                comment: field!(source, "comment")?,
                span: self.read_span(source)?,
            }));
        }
        Ok(InstanceStatement::Line(self.read_line_statement(source)?))
    }

    fn read_setting_value(&self, source: &Bound<'py, PyAny>) -> PyResult<SettingValue> {
        if let Ok(option) = source.cast::<PyString>() {
            return Ok(SettingValue::Option(option.extract()?));
        }
        if !source.is_instance(&self.types.number)? {
            return Err(unexpected(source, "a str or a Number"));
        }
        let value = Value {
            bits: field!(source, "value")?,
            format: self
                .types
                .lines
                .read_format(&field!(source, "value_format")?)?,
        };
        Number::new(value, field!(source, "width")?)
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
        if let Ok(value) = source.cast::<PyBool>() {
            let atom = Expression::Constant(value.is_true());
            return Ok((ExpressionPart::Atom(atom), Vec::new()));
        }
        if source.is_instance(&self.types.input)? {
            let atom = Expression::Input(field!(source, "name")?);
            return Ok((ExpressionPart::Atom(atom), Vec::new()));
        }
        if source.is_instance(&self.types.not)? {
            return Ok((ExpressionPart::Not, vec![field!(source, "operand")?]));
        }
        let operators = [
            (&self.types.and, Expression::And as fn(_, _) -> _),
            (&self.types.xor, Expression::Xor),
            (&self.types.or, Expression::Or),
        ];
        for (class, join) in operators {
            if source.is_instance(class)? {
                let operands = vec![field!(source, "left")?, field!(source, "right")?];
                return Ok((ExpressionPart::Join(join), operands));
            }
        }
        Err(unexpected(source, "an expression"))
    }

    fn read_net(&self, source: &Bound<'py, PyAny>) -> PyResult<Net> {
        let constant: Option<Bound<'py, PyAny>> = field!(source, "constant")?;
        let constant = constant
            .map(|member| self.types.constants.read(&member, "a Constant"))
            .transpose()?;
        Ok(Net {
            name: field!(source, "name")?,
            constant,
            comment: field!(source, "comment")?,
            statements: read_all(&field!(source, "statements")?, |statement| {
                self.read_net_statement(statement)
            })?,
            closing_comment: field!(source, "closing_comment")?,
            span: self.read_span(source)?,
        })
    }

    fn read_net_statement(&self, source: &Bound<'py, PyAny>) -> PyResult<NetStatement> {
        let kind: Option<Bound<'py, PyAny>> = field!(source, "kind")?;
        Ok(NetStatement {
            kind: kind
                .map(|kind| self.read_net_statement_kind(&kind))
                .transpose()?,
            comment: field!(source, "comment")?,
            span: self.read_span(source)?,
        })
    }

    fn read_net_statement_kind(&self, source: &Bound<'py, PyAny>) -> PyResult<NetStatementKind> {
        if source.is_instance(&self.types.pip_name)? {
            return Ok(NetStatementKind::Pip(read_pip_name(source)?));
        }
        let pin = || read_pin(&field!(source, "pin")?);
        if source.is_instance(&self.types.outpin)? {
            return Ok(NetStatementKind::Outpin(pin()?));
        }
        if source.is_instance(&self.types.inpin)? {
            return Ok(NetStatementKind::Inpin(pin()?));
        }
        if source.is_instance(&self.types.route)? {
            return Ok(NetStatementKind::Route(Route {
                start: self.read_route_start(&field!(source, "start")?)?,
                hops: read_all(&field!(source, "hops")?, |hop| self.read_hop(hop))?,
            }));
        }
        Err(unexpected(source, "an Outpin, Inpin, PipName or Route"))
    }

    fn read_route_start(&self, source: &Bound<'py, PyAny>) -> PyResult<RouteStart> {
        if let Some(constant) = self.types.constants.find(source) {
            return Ok(RouteStart::Constant(constant));
        }
        if source.is_instance(&self.types.pin)? {
            return Ok(RouteStart::Pin(read_pin(source)?));
        }
        if source.is_instance(&self.types.wire_name)? {
            return Ok(RouteStart::Wire(read_wire_name(source)?));
        }
        Err(unexpected(source, "a Pin, WireName or Constant"))
    }

    fn read_hop(&self, source: &Bound<'py, PyAny>) -> PyResult<Hop> {
        let link = self.types.links.read(&field!(source, "link")?, "a Link")?;
        let step = self.read_step(&field!(source, "step")?)?;
        Ok(Hop { link, step })
    }

    fn read_step(&self, source: &Bound<'py, PyAny>) -> PyResult<Step> {
        if source.is_instance(&self.types.pin)? {
            return Ok(Step::Pin(read_pin(source)?));
        }
        if source.is_instance(&self.types.wire_step)? {
            return Ok(Step::Wire {
                tile: field!(source, "tile")?,
                wire: field!(source, "wire")?,
            });
        }
        if source.is_instance(&self.types.through)? {
            return Ok(Step::Through {
                site: field!(source, "site")?,
                entry: field!(source, "entry")?,
                exit: field!(source, "exit")?,
            });
        }
        Err(unexpected(source, "a Pin, WireStep or Through"))
    }
}

fn read_pin(source: &Bound<'_, PyAny>) -> PyResult<Pin> {
    Ok(Pin {
        instance: field!(source, "instance")?,
        name: field!(source, "name")?,
    })
}

fn read_wire_name(source: &Bound<'_, PyAny>) -> PyResult<WireName> {
    Ok(WireName {
        tile: field!(source, "tile")?,
        wire: field!(source, "wire")?,
    })
}

fn read_pip_name(source: &Bound<'_, PyAny>) -> PyResult<PipName> {
    Ok(PipName {
        tile: field!(source, "tile")?,
        source: field!(source, "source")?,
        destination: field!(source, "destination")?,
    })
}
