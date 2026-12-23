use super::expressions::before_step;
use super::scopes::{Binding, Key, Origin};
use super::values::{List, MacroValue, NetId, Value};
use super::{Evaluator, Place, on_large_stack};
use crate::{Device, Lut, LutOutput, PipId, SiteId, SitePin, TileId, WireId};
use fasm::language::{
    Block, Entry, Expression, ExpressionKind, If, Item, LoadedProgram, Name, Postfix, Statement,
    Step, TextRange,
};
use fasm::{FileId, SettingValue};
use rustc_hash::FxHashSet;

/// The most different values of one name in an answer.
const MOST_VALUES: usize = 4;
/// The most times that a name is read to find different values.
const MOST_READS: usize = 1 << 10;
/// The most items of a list in the text of its value.
const MOST_ITEMS: usize = 4;

/// What the name at one place of a program stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NameUse {
    /// The place in the text where the name gets its value.
    pub origin: Option<(FileId, TextRange)>,
    /// The first different things that the name stands for, in the order of the evaluation.
    pub meanings: Vec<NameMeaning>,
    /// The number of calls that read the name, or 0 if no call does.
    pub calls: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NameMeaning {
    Value(NamedValue),
    /// A setting of a Bel, or the value that it gets.
    Setting {
        bel: SiteId,
        name: String,
    },
    /// The output of a LUT.
    LutOutput {
        bel: SiteId,
        lut: String,
        output: String,
    },
    /// The PIP that a path takes to the wire.
    Way(PipId),
}

/// A name with its type and its value, such as `base`, `Bel<LUT4>` and `X1Y13.A`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedValue {
    pub name: String,
    pub kind: String,
    /// Empty for a value without a text.
    pub text: String,
    pub subject: Subject,
}

/// The part of the device or of the program that a value stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Subject {
    Tile(TileId),
    Bel(SiteId),
    Wire(WireId),
    Pip(PipId),
    Pin(SitePin),
    /// The driver is the text of a pin or a constant.
    Net {
        driver: Option<String>,
    },
    Macro,
    Function,
    Instance,
    File,
    /// A number, a text, a truth value or a list.
    Data,
}

/// What a name can be at one place of a program.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reachable {
    /// Names of the program.
    Names(Vec<NamedValue>),
    /// The value before the place, whose parts are those of the device.
    PartsOf(NamedValue),
}

/// What the evaluator finds for a tool while it runs.
pub(super) enum Look<'a> {
    Name(NameLook),
    Reach(ReachLook<'a>),
}

/// The name at `byte`. The one with the shortest text wins.
pub(super) struct NameLook {
    file: FileId,
    byte: u32,
    found: Option<FoundName>,
}

struct FoundName {
    range: TextRange,
    origin: Option<Origin>,
    meanings: Vec<(NameMeaning, Option<NetId>)>,
    reads: usize,
    calls: FxHashSet<usize>,
}

/// The names when the evaluation comes to the start or to the end of a statement.
pub(super) struct ReachLook<'a> {
    file: FileId,
    moment: Moment,
    owner: Option<&'a Expression>,
    found: Option<Reachable>,
}

/// The start or the end of the statement that starts at `start`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Moment {
    start: u32,
    is_end: bool,
}

impl Moment {
    pub(super) fn before(range: TextRange) -> Self {
        Self {
            start: range.start,
            is_end: false,
        }
    }

    pub(super) fn after(range: TextRange) -> Self {
        Self {
            is_end: true,
            ..Self::before(range)
        }
    }
}

/// The moment when the names at `byte` have their values, in a block that has `byte`.
fn moment(block: &[Item<Statement>], byte: u32) -> Option<Moment> {
    let count = block.partition_point(|item| item.range.start < byte);
    let last = count.checked_sub(1).map(|last| &block[last]);
    if let Some(Item { value, range, .. }) = last.filter(|last| byte <= last.range.end) {
        let is_run = !matches!(value, Statement::Macro(_) | Statement::Function(_));
        let before = is_run.then(|| Moment::before(*range));
        return inner_block(value, byte)
            .and_then(|inner| moment(&inner.items, byte))
            .or(before);
    }
    let runs = |item: &&Item<Statement>| {
        !matches!(item.value, Statement::Macro(_) | Statement::Function(_))
    };
    let next = block[count..].iter().find(runs);
    let next = next.map(|item| Moment::before(item.range));
    next.or_else(|| {
        let last = block[..count].iter().rfind(runs)?;
        Some(Moment::after(last.range))
    })
}

/// The block of `statement` that `byte` is in, or the one before it.
fn inner_block(statement: &Statement, byte: u32) -> Option<&Block<Statement>> {
    match statement {
        Statement::Macro(source) => Some(&source.body),
        Statement::Function(source) => Some(&source.body),
        Statement::For(statement) => (statement.over.range.end <= byte).then_some(&statement.body),
        Statement::If(statement) => branch(statement, byte),
        _ => None,
    }
}

fn branch(statement: &If<Statement>, byte: u32) -> Option<&Block<Statement>> {
    let otherwise = statement.otherwise.as_ref();
    let is_otherwise = |block: &&Block<Statement>| {
        let first = block.items.first();
        first.is_some_and(|item| item.range.start <= byte)
    };
    let mut branches: Vec<_> = statement.branches.iter().collect();
    branches.retain(|branch| branch.condition.range.end <= byte);
    otherwise
        .filter(is_otherwise)
        .or_else(|| branches.last().map(|branch| &branch.body))
}

/// Evaluates `program` to find what the name at `byte` of `file` stands for. `None` if the
/// evaluation does not read a name there. Faults do not stop it.
pub fn name_at(
    program: &LoadedProgram,
    device: &Device,
    file: FileId,
    byte: u32,
) -> Option<NameUse> {
    on_large_stack(|| {
        let look = Look::Name(NameLook {
            file,
            byte,
            found: None,
        });
        let mut evaluator = Evaluator::looking(program, device, look).ok()?;
        evaluator.module(FileId::MAIN, "".into());
        evaluator.name_use()
    })
}

/// Evaluates `program` to find the names that can be at `byte` of `file`, or those after
/// `OWNER.` and `OWNER/`. `None` if the evaluation does not come there, or if `owner` has a
/// fault.
pub fn names_at(
    program: &LoadedProgram,
    device: &Device,
    file: FileId,
    byte: u32,
    owner: Option<&Expression>,
) -> Option<Reachable> {
    let statements = &program.files()[file.0 as usize].program.statements;
    let moment = moment(statements, byte)?;
    on_large_stack(|| {
        let look = Look::Reach(ReachLook {
            file,
            moment,
            owner,
            found: None,
        });
        let mut evaluator = Evaluator::looking(program, device, look).ok()?;
        evaluator.module(FileId::MAIN, "".into());
        match *evaluator.look? {
            Look::Reach(look) => look.found,
            Look::Name(_) => None,
        }
    })
}

/// A list of the first of `texts`.
fn list_text(count: u64, texts: impl Iterator<Item = String>) -> String {
    let mut texts: Vec<_> = texts.take(MOST_ITEMS).collect();
    if count > MOST_ITEMS as u64 {
        texts.push(format!("... {count} items"));
    }
    format!("[{}]", texts.join(", "))
}

impl<'a> Evaluator<'a> {
    fn looking(
        program: &'a LoadedProgram,
        device: &'a Device,
        look: Look<'a>,
    ) -> Result<Self, crate::DesignError> {
        Ok(Self {
            look: Some(Box::new(look)),
            ..Self::new(program, device)?
        })
    }

    fn macro_text(&self, value: &MacroValue<'a>) -> String {
        let name = &value.source.name.value;
        match &value.generics {
            None => name.to_string(),
            Some(values) => {
                let values: Vec<_> = values.iter().map(|value| self.text_of(value)).collect();
                format!("{name}<{}>", values.join(", "))
            }
        }
    }

    fn text_of(&self, value: &Value<'a>) -> String {
        let device = self.device;
        match value {
            Value::Int(int) => int.to_string(),
            Value::Bool(value) => value.to_string(),
            Value::Str(text) => format!("{text:?}"),
            Value::Bits(number) => SettingValue::Number((*number).clone()).to_string(),
            Value::Loc(tile) => device.tile_name(*tile).to_owned(),
            Value::Offset(offset) => offset.to_string(),
            Value::Bel(bel) => device.site_name(*bel).to_owned(),
            Value::Wire(wire) => device.wire_name(*wire).to_string(),
            Value::Pip(pip) => device.pip_name(*pip).text(fasm::Version::V2),
            Value::Pin(pin) => device.pin_text(*pin),
            Value::Macro(value) => self.macro_text(value),
            Value::Instance(instance) => instance.name.to_string(),
            Value::List(list) => match &**list {
                List::Range(range) => format!("{}..{}", range.start, range.end),
                List::Items { values, .. } => {
                    let texts = values.iter().map(|value| self.text_of(value));
                    list_text(values.len() as u64, texts)
                }
                List::Region(_) => format!("{} items", list.len(device)),
            },
            Value::Group(group) => match group.items() {
                Some(items) => {
                    let texts = items.map(|item| {
                        let value = item.value.as_ref();
                        value.map_or_else(|| "?".to_owned(), |value| self.text_of(value))
                    });
                    list_text(group.items.len() as u64, texts)
                }
                None => String::new(),
            },
            Value::Net(_) | Value::Function(_) | Value::Import(_) => String::new(),
        }
    }

    fn subject_of(&self, value: &Value<'a>) -> Subject {
        match value {
            Value::Loc(tile) => Subject::Tile(*tile),
            Value::Bel(bel) => Subject::Bel(*bel),
            Value::Wire(wire) => Subject::Wire(*wire),
            Value::Pip(pip) => Subject::Pip(*pip),
            Value::Pin(pin) => Subject::Pin(SitePin {
                site: pin.site,
                name: self.device.pin_name(*pin).to_owned(),
                direction: self.device.pin_direction(*pin),
            }),
            Value::Net(_) => Subject::Net { driver: None },
            Value::Macro(_) => Subject::Macro,
            Value::Function(_) => Subject::Function,
            Value::Instance(_) => Subject::Instance,
            Value::Import(_) => Subject::File,
            Value::Int(_)
            | Value::Bool(_)
            | Value::Str(_)
            | Value::Bits(_)
            | Value::Offset(_)
            | Value::List(_)
            | Value::Group(_) => Subject::Data,
        }
    }

    fn named(&self, name: String, value: &Value<'a>) -> NamedValue {
        let kind = match value {
            Value::Bel(bel) => format!("Bel<{}>", self.device.site_type(*bel)),
            Value::Function(_) => "function".to_owned(),
            Value::Import(_) => "file".to_owned(),
            Value::Group(_) => "List".to_owned(),
            Value::List(_)
            | Value::Int(_)
            | Value::Bool(_)
            | Value::Str(_)
            | Value::Bits(_)
            | Value::Loc(_)
            | Value::Offset(_)
            | Value::Wire(_)
            | Value::Pip(_)
            | Value::Pin(_)
            | Value::Net(_)
            | Value::Macro(_)
            | Value::Instance(_) => value
                .kind()
                .map(|kind| kind.to_string())
                .unwrap_or_default(),
        };
        NamedValue {
            name,
            kind,
            text: self.text_of(value),
            subject: self.subject_of(value),
        }
    }

    /// Notes a name at `range` with its value, or with none if that has a fault.
    #[cold]
    pub(super) fn note(
        &mut self,
        range: TextRange,
        origin: Option<Origin>,
        name: impl FnOnce() -> String,
        value: Option<&Value<'a>>,
    ) {
        self.note_meaning(range, origin, |this| {
            let value = value?;
            let net = match value {
                Value::Net(net) => Some(*net),
                _ => None,
            };
            Some((NameMeaning::Value(this.named(name(), value)), net))
        });
    }

    fn note_meaning(
        &mut self,
        range: TextRange,
        origin: Option<Origin>,
        meaning: impl FnOnce(&Self) -> Option<(NameMeaning, Option<NetId>)>,
    ) {
        let body = self.bodies.last().expect("a statement has a body");
        let (file, call) = (body.file, body.call.is_some().then_some(body.frame.number));
        let Some(Look::Name(look)) = self.look.as_deref() else {
            return;
        };
        let length = |range: TextRange| range.end - range.start;
        let has_byte = range.start <= look.byte && look.byte < range.end;
        let known = look.found.as_ref();
        let is_longer = known.is_some_and(|known| length(known.range) < length(range));
        if file != Some(look.file) || !has_byte || is_longer {
            return;
        }
        let is_read = known.is_none_or(|known| known.range != range || known.reads < MOST_READS);
        let meaning = is_read.then(|| meaning(self)).flatten();
        let Some(Look::Name(look)) = self.look.as_deref_mut() else {
            return;
        };
        let found = look.found.take_if(|known| known.range == range);
        let found = look.found.insert(found.unwrap_or_else(|| FoundName {
            range,
            origin,
            meanings: Vec::new(),
            reads: 0,
            calls: FxHashSet::default(),
        }));
        found.reads += 1;
        found.calls.extend(call);
        if let Some(meaning) = meaning
            && found.meanings.len() < MOST_VALUES
            && !found.meanings.contains(&meaning)
        {
            found.meanings.push(meaning);
        }
    }

    pub(super) fn note_name(&mut self, name: &Name, range: TextRange, value: Option<&Value<'a>>) {
        let binding = self.lookup(name.as_str());
        let origin = binding.map(|binding| binding.origin);
        self.note(range, origin, || name.as_str().to_owned(), value);
    }

    pub(super) fn note_binding(&mut self, name: &str, range: TextRange, binding: &Binding<'a>) {
        let value = binding.value.as_ref();
        self.note(range, Some(binding.origin), || name.to_owned(), value);
    }

    /// Notes the name in step `index` of `postfix`, which goes from one value to another.
    pub(super) fn note_step(
        &mut self,
        from: &Value<'a>,
        value: Option<&Value<'a>>,
        (postfix, index): (&'a Postfix, usize),
    ) {
        let step = postfix.steps.iter().nth(index).expect("the step exists");
        let (Step::Field(name) | Step::Wire(name)) = &step.value else {
            return;
        };
        let binding = match from {
            Value::Instance(instance) => instance.names.names.get(name.as_str()),
            Value::Import(module) => self.modules[module.0].names.get(name.as_str()),
            Value::Group(group) => group.get(Key::Field(name.as_str())),
            _ => None,
        };
        let origin = binding.map(|binding| binding.origin);
        let text = || before_step(postfix, index + 1);
        self.note(step.range, origin, text, value);
    }

    pub(super) fn note_parameters(&mut self) {
        let body = self.bodies.last_mut().expect("a call has a body");
        let parameters = std::mem::take(&mut body.scopes[0].names);
        for (name, binding) in &parameters {
            self.note_binding(name, binding.origin.range, binding);
        }
        let body = self.bodies.last_mut().expect("a call has a body");
        body.scopes[0].names = parameters;
    }

    pub(super) fn note_target(&mut self, place: &Place<'a>, value: Option<&Value<'a>>) {
        let name = || {
            let mut name = place.root.to_owned();
            for key in &place.keys {
                match key {
                    Key::Field(field) => name.extend([".", field]),
                    Key::Index(index) => name += &format!("[{index}]"),
                }
            }
            name
        };
        self.note(place.origin.range, Some(place.origin), name, value);
    }

    /// Notes the setting or the LUT output that `entry` gives a value.
    pub(super) fn note_entry(
        &mut self,
        entry: &Entry,
        bel: SiteId,
        output: Option<(&Lut, &LutOutput)>,
    ) {
        let names: Vec<_> = entry.name.iter().map(|name| name.value.as_str()).collect();
        let name = names.join(".");
        let meaning = match output {
            Some((lut, output)) => NameMeaning::LutOutput {
                bel,
                lut: lut.name.clone(),
                output: output.name.clone(),
            },
            None if self.device.setting(bel, &name).is_ok() => NameMeaning::Setting { bel, name },
            None => return,
        };
        let range = entry.name.first.range.through(entry.name.last().range);
        self.note_part(range, meaning.clone());
        if let (NameMeaning::Setting { .. }, Some(value)) = (&meaning, &entry.value)
            && !matches!(&value.value, ExpressionKind::Name(name) if self.lookup(name.as_str()).is_some())
        {
            self.note_part(value.range, meaning);
        }
    }

    /// Notes the PIP that a path takes from `from` to the wire at the end of `to`.
    pub(super) fn note_way(&mut self, from: WireId, to: WireId, expression: &Expression) {
        if let Ok(pip) = self.device.pip(from, to) {
            let range = match &expression.value {
                ExpressionKind::Postfix(postfix) => postfix.steps.last().range,
                _ => expression.range,
            };
            self.note_part(range, NameMeaning::Way(pip));
        }
    }

    pub(super) fn note_part(&mut self, range: TextRange, part: NameMeaning) {
        self.note_meaning(range, None, |_| Some((part, None)));
    }

    /// Finds the names of a [`ReachLook`] if this is its moment.
    #[cold]
    pub(super) fn reach(&mut self, moment: Moment) {
        let file = self.body().file;
        let owner = match self.look.as_deref() {
            Some(Look::Reach(look))
                if look.found.is_none() && look.moment == moment && Some(look.file) == file =>
            {
                look.owner
            }
            _ => return,
        };
        let faults = self.found.len();
        let reachable = match owner {
            Some(owner) => self.callee(owner).ok().map(|value| self.parts_of(&value)),
            None => Some(Reachable::Names(self.visible_names())),
        };
        self.found.truncate(faults);
        self.budget = None;
        if let Some(Look::Reach(look)) = self.look.as_deref_mut() {
            look.found = reachable;
        }
    }

    fn visible_names(&self) -> Vec<NamedValue> {
        let mut known = FxHashSet::default();
        let names = self.visible().flat_map(|scope| scope.names.iter());
        let new = names.filter(|(name, _)| known.insert(**name));
        self.named_all(new.map(|(name, binding)| (*name, binding)))
    }

    fn named_all<'n>(
        &self,
        names: impl Iterator<Item = (&'n str, &'n Binding<'a>)>,
    ) -> Vec<NamedValue>
    where
        'a: 'n,
    {
        let named = |(name, binding): (&str, &Binding<'a>)| {
            Some(self.named(name.to_owned(), binding.value.as_ref()?))
        };
        let mut named: Vec<_> = names.filter_map(named).collect();
        named.sort_unstable_by(|one, other| one.name.cmp(&other.name));
        named
    }

    fn parts_of(&self, value: &Value<'a>) -> Reachable {
        let names = match value {
            Value::Instance(instance) => &instance.names.names,
            Value::Import(module) => &self.modules[module.0].names,
            Value::Group(group) => &group.fields,
            _ => return Reachable::PartsOf(self.named(String::new(), value)),
        };
        Reachable::Names(self.named_all(names.iter().map(|(name, binding)| (*name, binding))))
    }

    /// Whether the evaluation of the file-level statement at `range` answers the look.
    pub(super) fn is_answered_by(&self, range: TextRange) -> bool {
        let Some(Look::Name(look)) = self.look.as_deref() else {
            return false;
        };
        let has_net = |found: &FoundName| found.meanings.iter().any(|(_, net)| net.is_some());
        let is_found = look.found.as_ref().is_some_and(|found| !has_net(found));
        is_found && range.start <= look.byte && look.byte < range.end
    }

    fn name_use(&mut self) -> Option<NameUse> {
        let Some(Look::Name(NameLook {
            found: Some(found), ..
        })) = self.look.take().map(|look| *look)
        else {
            return None;
        };
        let has_net = found.meanings.iter().any(|(_, net)| net.is_some());
        let drivers = match has_net {
            true => self.driver_texts(),
            false => Vec::new(),
        };
        let meanings = found.meanings.into_iter().map(|(mut meaning, net)| {
            if let (NameMeaning::Value(value), Some(net)) = (&mut meaning, net) {
                let driver = drivers.get(net.0).cloned().flatten();
                value.subject = Subject::Net { driver };
            }
            meaning
        });
        Some(NameUse {
            origin: (found.origin).map(|Origin { file, range }| (file, range)),
            meanings: meanings.collect(),
            calls: found.calls.len(),
        })
    }
}
