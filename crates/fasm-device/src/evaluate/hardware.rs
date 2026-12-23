use super::fault::{Hardware, Meaning, ProgramFault, Role, closest_name};
use super::nets::NetText;
use super::values::{List, Region, Value};
use super::{Evaluated, Evaluator, Flow, Place, Reported};
use crate::{Fault, Lut, LutOutput, SettingKind, SiteId};
use fasm::language::{
    BinaryOperator, Block, ConfigStatement, Configure, Entry, EntryBits, Expression,
    ExpressionKind, Feature, Item, Name, TextRange, UnaryOperator,
};
use fasm::{
    Address, Expression as Logic, InstanceStatement, Line, LineStatement, Number, Prohibit,
    ProhibitKind, Setting, SettingValue, Span, Value as Bits, ValueFormat,
};
use rustc_hash::FxHashMap;
use std::borrow::Cow;
use std::rc::Rc;

/// The hardware that the statements have made so far, in the order of the text.
#[derive(Default)]
pub(super) struct Parts {
    pub(super) items: Vec<Part>,
    pub(super) cells: FxHashMap<SiteId, Cell>,
    /// The cell with each name, and the number of the call that made it.
    cell_names: FxHashMap<Rc<str>, (SiteId, usize)>,
    pub(super) nets: Vec<NetText>,
}

pub(super) enum Part {
    Line(LineStatement),
    Cell(SiteId, Vec<InstanceStatement>),
    /// The place of a statement in [`Parts::nets`].
    Net(usize),
    Prohibit(Prohibit),
}

/// The configuration of a Bel.
pub(super) struct Cell {
    pub(super) name: Rc<str>,
    pub(super) span: Option<Span>,
}

impl Parts {
    pub(super) fn line(&mut self, feature: Feature, span: Option<Span>) {
        let line = line_of(feature);
        self.items.push(Part::Line(LineStatement { line, span }));
    }
}

fn line_of(feature: Feature) -> Line {
    Line {
        set_feature: Some(feature.set_feature),
        annotations: feature.annotations,
        comment: None,
    }
}

/// `number` as FASM writes it without a base.
fn plain(number: i64) -> Option<Number> {
    let value = Bits {
        bits: u64::try_from(number).ok()?.into(),
        format: ValueFormat::Plain,
    };
    Number::new(value, None).ok()
}

/// The number that `value` stands for in FASM, if it is a Bits or an Int that is not negative.
fn number_of<'a>(value: &Value<'a>) -> Option<Cow<'a, Number>> {
    match value {
        Value::Bits(number) => Some(Cow::Borrowed(number)),
        Value::Int(int) => plain(*int).map(Cow::Owned),
        _ => None,
    }
}

/// The output of a LUT, with what a fault says about it.
#[derive(Clone, Copy)]
struct Output<'a> {
    bel: SiteId,
    lut: &'a Lut,
    output: &'a LutOutput,
}

impl<'a> Evaluator<'a> {
    /// `BEL { ENTRIES }`. The cell gets the name of `place`, or that of its Bel.
    pub(super) fn configure(
        &mut self,
        configure: &'a Configure,
        place: Option<&Place<'a>>,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        self.allow_hardware("the configuration of a Bel", range)?;
        let bel = match self.expression(&configure.bel)? {
            Value::Bel(bel) => bel,
            other => {
                let range = configure.bel.range;
                return Err(self.wrong_type(range, Role::Configured, "a Bel", &other));
            }
        };
        if self.is_repeated() {
            self.work(configure.entries.items.len(), range)?;
        }
        let span = self.span(range);
        let name = match place {
            Some(place) => place.full.clone(),
            None => self.device.site_name(bel).into(),
        };
        if let Some(cell) = self.parts.cells.get(&bel) {
            let other = self.sources().place(cell.span.as_ref());
            let bel = self.device.site_name(bel).to_owned();
            return Err(self.report(range, ProgramFault::ConfiguredTwice { bel, other }));
        }
        if let Some(&(known, call)) = self.parts.cell_names.get(&name) {
            let in_loop = place.and_then(|place| place.name.loop_name(call));
            let fault = ProgramFault::SharedName {
                kind: Hardware::Cell,
                name: name.to_string(),
                other: self.sources().place(self.parts.cells[&known].span.as_ref()),
                in_loop: in_loop.map(str::to_owned),
            };
            return Err(self.report(range, fault));
        }
        let call = self.body().frame.number;
        self.parts.cell_names.insert(name.clone(), (bel, call));
        self.parts.cells.insert(bel, Cell { name, span });
        let place = self.parts.items.len();
        self.parts.items.push(Part::Cell(bel, Vec::new()));
        let mut statements = Vec::with_capacity(configure.entries.items.len());
        self.entries(&configure.entries, bel, &mut statements);
        self.parts.items[place] = Part::Cell(bel, statements);
        Ok(Value::Bel(bel))
    }

    fn entries(
        &mut self,
        block: &'a Block<ConfigStatement>,
        bel: SiteId,
        statements: &mut Vec<InstanceStatement>,
    ) -> Flow<'a> {
        for Item { value, range, .. } in &block.items {
            let mut run = |this: &mut Self, block| this.entries(block, bel, statements);
            match value {
                ConfigStatement::Entry(entry) => {
                    if let Ok(statement) = self.entry(entry, bel, *range) {
                        statements.push(statement);
                    }
                }
                ConfigStatement::For(statement) => drop(self.each(statement, &mut run)),
                ConfigStatement::If(statement) => drop(self.choose(statement, &mut run)),
            }
        }
        Flow::Next
    }

    fn entry(
        &mut self,
        entry: &'a Entry,
        bel: SiteId,
        range: TextRange,
    ) -> Evaluated<InstanceStatement> {
        let device = self.device;
        let names: Vec<_> = entry.name.iter().map(|name| name.value.as_str()).collect();
        let name = names.join(".");
        let (Some(value), None) = (&entry.value, &entry.bits) else {
            return self.feature_entry(entry, name, range);
        };
        let lut = match names[..] {
            [lut, output] => (device.luts(bel).iter())
                .find(|known| known.name == lut)
                .map(|lut| (lut, output)),
            _ => None,
        };
        let output = lut.and_then(|(lut, output)| {
            let output = lut.outputs.iter().find(|known| known.name == output)?;
            Some(Output { bel, lut, output })
        });
        if self.look.is_some() {
            self.note_entry(entry, bel, output.map(|output| (output.lut, output.output)));
        }
        if let Some(output) = output {
            return Ok(InstanceStatement::Lut(fasm::Lut {
                name: output.lut.name.clone(),
                output: output.output.name.clone(),
                function: self.logic(value, output)?,
                annotations: entry.annotations.clone(),
                comment: None,
                span: self.span(range),
            }));
        }
        if let Some(setting) = device.settings(bel).iter().find(|known| known.name == name) {
            return Ok(InstanceStatement::Setting(Setting {
                name,
                value: self.setting_value(value, setting, bel)?,
                annotations: entry.annotations.clone(),
                comment: None,
                span: self.span(range),
            }));
        }
        let checked = self.check_feature(&name, value, lut, bel);
        self.reporting(range, checked)?;
        self.feature_entry(entry, name, range)
    }

    /// Fails if `name`, which is no setting and no output of a LUT, cannot be a feature of the
    /// Bel. `lut` is the one that `name` starts with, and what comes after it.
    fn check_feature(
        &self,
        name: &str,
        value: &Expression,
        lut: Option<(&Lut, &str)>,
        bel: SiteId,
    ) -> Result<(), Box<Fault>> {
        let device = self.device;
        if let (Some((lut, output)), None) = (lut, value.value.literal()) {
            let known = lut.outputs.iter().map(|output| output.name.clone());
            let fault = Fault::UnknownLutOutput {
                site: device.site_name(bel).to_owned(),
                lut: lut.name.clone(),
                output: output.to_owned(),
                known: known.collect(),
            };
            return Err(fault.into());
        }
        if let ExpressionKind::Name(option) = &value.value
            && self.lookup(option.as_str()).is_none()
        {
            let unknown = device.setting(bel, name);
            return Err((unknown.expect_err("the Bel does not have the setting")).into());
        }
        match device.has_site_feature(bel, name) {
            Ok(false) => Err(self.unknown_entry(bel, name).into()),
            Ok(true) | Err(_) => Ok(()),
        }
    }

    fn unknown_entry(&self, bel: SiteId, name: &str) -> ProgramFault {
        let device = self.device;
        let settings = device.settings(bel).iter().map(|setting| &setting.name);
        let outputs = (device.luts(bel).iter()).flat_map(|lut| {
            (lut.outputs.iter()).map(|output| format!("{}.{}", lut.name, output.name))
        });
        let mut known: Vec<_> = settings.cloned().chain(outputs).collect();
        let named = known.len();
        for feature in device.site_features(bel) {
            if !known[..named].iter().any(|name| name == feature) {
                known.push(feature.to_owned());
            }
        }
        ProgramFault::UnknownEntry {
            bel: device.site_name(bel).to_owned(),
            similar: closest_name(name, known.iter().map(String::as_str)),
            name: name.to_owned(),
            known,
        }
    }

    /// A feature relative to the Bel.
    fn feature_entry(
        &mut self,
        entry: &'a Entry,
        name: String,
        range: TextRange,
    ) -> Evaluated<InstanceStatement> {
        let address = match &entry.bits {
            None => None,
            Some(EntryBits::Range(address)) => Some(*address),
            Some(EntryBits::Index(expression)) => {
                let index = self.int(expression, Role::Index)?;
                let bit = u32::try_from(index).map(Address::bit).map_err(|_| {
                    let expected = "an Int from 0 to 4294967295";
                    let found = Value::Int(index);
                    self.wrong_type(expression.range, Role::Index, expected, &found)
                });
                Some(bit?)
            }
        };
        let number = match &entry.value {
            None => None,
            Some(value) => Some(self.number(value, || Role::Feature { name: name.clone() })?),
        };
        let annotations = entry.annotations.clone();
        let feature = Feature::new(name, address, number.as_deref(), annotations);
        let feature = self.reporting(range, feature.map_err(ProgramFault::from))?;
        Ok(InstanceStatement::Line(LineStatement {
            line: line_of(feature),
            span: self.span(range),
        }))
    }

    fn number(
        &mut self,
        expression: &'a Expression,
        role: impl FnOnce() -> Role,
    ) -> Evaluated<Cow<'a, Number>> {
        if let Some(literal) = expression.value.literal() {
            return Ok(literal);
        }
        let value = self.expression(expression)?;
        number_of(&value).ok_or_else(|| {
            let expected = "a Bits or an Int that is not negative";
            self.wrong_type(expression.range, role(), expected, &value)
        })
    }

    /// The value of a setting. A name can be one of its options, without quotes.
    fn setting_value(
        &mut self,
        value: &'a Expression,
        setting: &'a crate::Setting,
        bel: SiteId,
    ) -> Evaluated<SettingValue> {
        if let ExpressionKind::Name(name) = &value.value
            && let Some(option) = self.option(name, setting, bel, value.range)?
        {
            return Ok(option);
        }
        if let ExpressionKind::Str(text) = &value.value {
            return Ok(SettingValue::Option(text.to_string()));
        }
        if let Some(literal) = value.value.literal() {
            return Ok(SettingValue::Number(literal.into_owned()));
        }
        let found = self.expression(value)?;
        if let Value::Str(text) = &found {
            return Ok(SettingValue::Option(text.to_string()));
        }
        let number = number_of(&found).map(Cow::into_owned);
        number.map(SettingValue::Number).ok_or_else(|| {
            let role = Role::Setting {
                name: setting.name.clone(),
            };
            let expected = "a Str, a Bits or an Int that is not negative";
            self.wrong_type(value.range, role, expected, &found)
        })
    }

    /// The option of `setting` called `name`, or `None` if `name` is a value of the program.
    fn option(
        &mut self,
        name: &'a Name,
        setting: &'a crate::Setting,
        bel: SiteId,
        range: TextRange,
    ) -> Evaluated<Option<SettingValue>> {
        let text = name.as_str();
        let value = match self.lookup(text).map(|binding| &binding.value) {
            Some(None) => return Err(Reported),
            Some(Some(Value::Str(_) | Value::Int(_) | Value::Bits(_))) => Some(true),
            Some(Some(_)) => Some(false),
            None => None,
        };
        let SettingKind::Options(options) = &setting.value else {
            return Ok(None);
        };
        let is_option = options.iter().any(|(option, _)| option == text);
        match (value, is_option) {
            (Some(true), true) => {
                let fault = ProgramFault::AmbiguousName {
                    name: text.to_owned(),
                    other: Meaning::Option {
                        setting: setting.name.clone(),
                    },
                };
                Err(self.report(range, fault))
            }
            (_, true) => Ok(Some(SettingValue::Option(text.to_owned()))),
            (Some(_), false) => Ok(None),
            (None, false) => {
                let known = options.iter().map(|(option, _)| option.clone());
                let fault = Fault::UnknownOption {
                    site: self.device.site_name(bel).to_owned(),
                    setting: setting.name.clone(),
                    option: SettingValue::Option(text.to_owned()),
                    known: known.map(SettingValue::Option).collect(),
                };
                Err(self.report(range, fault))
            }
        }
    }

    /// The function of a LUT, where a name is an input or a Bool.
    fn logic(&mut self, expression: &'a Expression, output: Output<'a>) -> Evaluated<Logic> {
        let range = expression.range;
        let value = match &expression.value {
            ExpressionKind::Name(name) => match self.input(name, output, range)? {
                Some(input) => return Ok(input),
                None => self.expression(expression)?,
            },
            ExpressionKind::Unary(UnaryOperator::Not, operand) => {
                return Ok(Logic::Not(self.logic(operand, output)?.into()));
            }
            ExpressionKind::Binary(binary) => {
                let join = match binary.rest().first.0 {
                    BinaryOperator::And => Logic::And,
                    BinaryOperator::Xor => Logic::Xor,
                    BinaryOperator::Or => Logic::Or,
                    _ => return self.logic_constant(expression),
                };
                let mut left = self.logic(binary.first(), output)?;
                for (_, right) in binary.rest().iter() {
                    left = join(left.into(), self.logic(right, output)?.into());
                }
                return Ok(left);
            }
            _ => return self.logic_constant(expression),
        };
        self.constant_of(&value, range)
    }

    fn logic_constant(&mut self, expression: &'a Expression) -> Evaluated<Logic> {
        let value = self.expression(expression)?;
        self.constant_of(&value, expression.range)
    }

    fn constant_of(&mut self, value: &Value<'a>, range: TextRange) -> Evaluated<Logic> {
        match value {
            Value::Bool(value) => Ok(Logic::Constant(*value)),
            Value::Bits(number) if number.width() == Some(1) => {
                Ok(Logic::Constant(number.value().bits.bit(0)))
            }
            other => {
                let expected = "an input of the LUT, a Bool, `1'b0` or `1'b1`";
                Err(self.wrong_type(range, Role::LutFunction, expected, other))
            }
        }
    }

    /// The input of the LUT called `name`, or `None` if `name` is a value of the program.
    fn input(
        &mut self,
        name: &'a Name,
        Output { bel, lut, output }: Output<'a>,
        range: TextRange,
    ) -> Evaluated<Option<Logic>> {
        let text = name.as_str();
        let value = match self.lookup(text).map(|binding| &binding.value) {
            Some(None) => return Err(Reported),
            Some(Some(value)) => Some(matches!(value, Value::Bool(_))),
            None => None,
        };
        let is_input = output.inputs.iter().any(|input| input == text);
        match (value, is_input) {
            (Some(true), true) => {
                let fault = ProgramFault::AmbiguousName {
                    name: text.to_owned(),
                    other: Meaning::LutInput {
                        lut: lut.name.clone(),
                    },
                };
                Err(self.report(range, fault))
            }
            (_, true) => Ok(Some(Logic::Input(text.to_owned()))),
            (Some(_), false) => Ok(None),
            (None, false) => {
                let fault = Fault::UnknownLutInput {
                    site: self.device.site_name(bel).to_owned(),
                    lut: lut.name.clone(),
                    output: output.name.clone(),
                    input: text.to_owned(),
                    known: output.inputs.clone(),
                };
                Err(self.report(range, fault))
            }
        }
    }

    /// Keeps the parts of `value` free. A whole region stays one part.
    pub(super) fn prohibit(&mut self, value: &Value<'a>, range: TextRange) -> Evaluated<()> {
        self.allow_hardware("`prohibit`", range)?;
        let span = self.span(range);
        let device = self.device;
        let kind = match value {
            Value::Bel(bel) => ProhibitKind::Bel(device.site_name(*bel).to_owned()),
            Value::Wire(wire) => ProhibitKind::Wire(device.wire_name(*wire)),
            Value::Pip(pip) => ProhibitKind::Pip(device.pip_name(*pip)),
            Value::List(list) => match &**list {
                List::Region(Region {
                    corners,
                    part: None,
                }) => {
                    let [from, to] = corners.map(|tile| device.tile_name(tile).to_owned());
                    ProhibitKind::Region { from, to }
                }
                _ => {
                    for part in list.values(device) {
                        self.prohibit(&part, range)?;
                    }
                    return Ok(());
                }
            },
            _ => unreachable!("a call checks the types of its arguments"),
        };
        let prohibit = Prohibit { kind, span };
        self.parts.items.push(Part::Prohibit(prohibit));
        Ok(())
    }
}
