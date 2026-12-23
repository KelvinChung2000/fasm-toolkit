use super::fault::{Hardware, MOST_STEPS, ProgramFault};
use super::nets::constant_names;
use super::taken;
use crate::fault::{Faults, Sources, settled};
use crate::{Constant, DesignError, Device, Fault, SiteId};
use fasm::language::{
    Argument, Assign, Assigned, BinaryOperator, Block, Call, ConfigStatement, Configure, Entry,
    EntryBits, Expression, ExpressionKind, Feature, Header, Hop, Item, Located, Margin, Name,
    NonEmpty, Notes, Path, Program, Statement, Step, Target, TargetStep, TextRange, UnaryOperator,
};
use fasm::{
    Design, FileId, Instance, InstanceStatement, Item as FlatItem, Line, LineStatement, Link, Net,
    NetStatementKind, Number, Pin, PipName, Place, ProhibitKind, ReserveKind, Route, RouteStart,
    SettingValue, Span, ValueFormat, WireName,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::borrow::Cow;

/// A flat design as a program, which gives the same design when it is evaluated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FlatProgram {
    pub program: Program,
    /// The cells and the nets that have another name in the text.
    pub renamed: Vec<Renamed>,
}

/// A cell or a net whose name no program can define next to the others, so that it has the name
/// of its Bel or its driver.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Renamed {
    pub kind: Hardware,
    pub name: String,
    pub new_name: String,
}

/// Writes a flat design as assignments, paths, `prohibit` calls and lines of FASM. Comments are
/// left out.
///
/// Fails for a design that is not elaborated and for a part that has no text in FASM++ 2.
pub fn flat_program(design: &Design, device: &Device) -> Result<FlatProgram, DesignError> {
    let mut writer = Writer {
        device,
        faults: Faults::new(Sources::of(design)),
        names: Names {
            device,
            defined: FxHashMap::default(),
            roots: FxHashSet::default(),
        },
        cells: FxHashMap::default(),
        renamed: Vec::new(),
        statements: Vec::new(),
    };
    let header = writer.header(design);
    let is_net = |item: &&FlatItem| matches!(item, FlatItem::Net(_));
    for item in design.items.iter().filter(|item| !is_net(item)) {
        writer.item(item);
    }
    let nets = design.items.iter().filter_map(|item| match item {
        FlatItem::Net(net) => Some(net),
        _ => None,
    });
    let nets: Vec<_> = nets.map(|net| (net, writer.net_name(net))).collect();
    for (net, name) in nets {
        writer.net(net, name);
    }
    settled(writer.faults.found)?;
    Ok(FlatProgram {
        program: Program {
            file: FileId::MAIN,
            header: header.expect("a design without a header is a fault"),
            imports: Vec::new(),
            statements: writer.statements,
            end: Vec::new(),
        },
        renamed: writer.renamed,
    })
}

fn located<T>(value: T) -> Located<T> {
    let range = TextRange::default();
    Located { value, range }
}

fn item<T>(value: T) -> Item<T> {
    Item {
        value,
        range: TextRange::default(),
        notes: Notes::default(),
    }
}

fn block<T>(items: impl IntoIterator<Item = T>) -> Block<T> {
    Block {
        items: items.into_iter().map(item).collect(),
        notes: Notes::default(),
    }
}

/// `None` without items.
fn non_empty<T>(items: Vec<T>) -> Option<NonEmpty<T>> {
    let mut items = items.into_iter();
    let first = items.next()?;
    let rest = items.collect();
    Some(NonEmpty { first, rest })
}

type Written<T> = Result<T, Box<Fault>>;

fn name(text: &str) -> Written<Name> {
    let name = Name::new(text);
    name.ok_or_else(|| {
        let name = text.to_owned();
        ProgramFault::NoName { name }.into()
    })
}

fn no_text(part: &'static str, way_out: &'static str) -> Box<Fault> {
    ProgramFault::NoText { part, way_out }.into()
}

fn named(text: &str) -> Written<Expression> {
    Ok(located(ExpressionKind::Name(name(text)?)))
}

fn field(from: Expression, text: &str) -> Written<Expression> {
    Ok(from.with_step(located(Step::Field(name(text)?))))
}

fn wire(tile: &str, text: &str) -> Written<Expression> {
    Ok(named(tile)?.with_step(located(Step::Wire(name(text)?))))
}

/// `TILE.NAME` for a Bel with the name of its tile, else the name alone.
fn bel(device: &Device, site: SiteId) -> Written<Expression> {
    let (tile, site) = (
        device.tile_name(device.site_tile(site)),
        device.site_name(site),
    );
    let short = site
        .strip_prefix(tile)
        .and_then(|rest| rest.strip_prefix('.'));
    match short {
        Some(short) => field(named(tile)?, short),
        None => named(site),
    }
}

fn is_plain(name: &str) -> bool {
    Name::new(name).is_some_and(|written| written.to_string() == name)
}

/// The target that spells `text`, such as `a.b[3]`, if it has only plain names and indices.
fn target(text: &str) -> Option<Target> {
    let mut root = None;
    let mut steps = Vec::new();
    for part in text.split('.') {
        let (field, indices) = part.split_at(part.find('[').unwrap_or(part.len()));
        if !is_plain(field) {
            return None;
        }
        match root {
            None => root = Some(located(Name::new(field)?)),
            Some(_) => steps.push(located(TargetStep::Field(Name::new(field)?))),
        }
        for index in indices.split_inclusive(']') {
            let digits = index.strip_prefix('[')?.strip_suffix(']')?;
            let index: i64 = digits.parse().ok()?;
            if index.to_string() != digits || index < 0 {
                return None;
            }
            let index = located(ExpressionKind::Int(index));
            steps.push(located(TargetStep::Index(index)));
        }
    }
    let is_short = steps.len() <= MOST_STEPS;
    root.filter(|_| is_short).map(|name| Target { name, steps })
}

fn quoted(text: &str) -> Option<Target> {
    let name = located(Name::new(text)?);
    let steps = Vec::new();
    Some(Target { name, steps })
}

/// The names that the text defines.
struct Names<'a> {
    device: &'a Device,
    /// Each name and each start of one. It is true for a name that has a value.
    defined: FxHashMap<String, bool>,
    /// The first part of each name.
    roots: FxHashSet<String>,
}

impl Names<'_> {
    /// The target for a value called `text`, or `None` if the others leave no place for it.
    fn define(&mut self, text: &str) -> Option<Target> {
        [target(text), quoted(text)]
            .into_iter()
            .flatten()
            .find(|target| self.add(target))
    }

    fn add(&mut self, target: &Target) -> bool {
        let root = target.name.value.as_str();
        if taken(root, self.device).is_some() {
            return false;
        }
        let mut starts = vec![target.name.value.to_string()];
        for step in &target.steps {
            let start = starts.last().expect("a target has a name");
            starts.push(match &step.value {
                TargetStep::Field(name) => format!("{start}.{name}"),
                TargetStep::Index(index) => format!("{start}[{index}]"),
            });
        }
        let full = starts.pop().expect("a target has a name");
        let is_value = |start| self.defined.get(start) == Some(&true);
        if self.defined.contains_key(&full) || starts.iter().any(is_value) {
            return false;
        }
        self.roots.insert(root.to_owned());
        self.defined
            .extend(starts.into_iter().map(|start| (start, false)));
        self.defined.insert(full, true);
        true
    }
}

struct Cell {
    site: SiteId,
    /// The text that stands for the Bel in a path.
    bel: Expression,
    name: String,
}

struct Writer<'a> {
    device: &'a Device,
    faults: Faults<'a>,
    names: Names<'a>,
    /// The cells by their names in the design.
    cells: FxHashMap<&'a str, Cell>,
    renamed: Vec<Renamed>,
    statements: Vec<Item<Statement>>,
}

const ELABORATE: &str = "Run `elaborate` first";
const ANNOTATIONS: &str = "a line with annotations only";

impl<'a> Writer<'a> {
    fn header(&mut self, design: &Design) -> Option<Header> {
        let Some(header) = &design.header else {
            let fault = no_text("a design without a header", "Give it one");
            self.faults.report(*fault, None);
            return None;
        };
        let written = name(&header.name).map(|name| Header {
            version_comment: None,
            name: located(name),
            part: located(header.part.as_str().into()),
            notes: Notes::default(),
        });
        self.reporting(header.span.as_ref(), written)
    }

    fn reporting<T>(&mut self, span: Option<&Span>, written: Written<T>) -> Option<T> {
        self.faults.reporting(span, written.map_err(|fault| *fault))
    }

    /// Adds a statement, after an empty line if it is the first one of its kind.
    fn add(&mut self, statement: Statement) {
        let kind = |statement: &Statement| match statement {
            Statement::Assign(Assign { value, .. }) => match value {
                Assigned::Configure(_) => 0,
                _ => 1,
            },
            Statement::Configure(_) => 0,
            Statement::Path(_) => 1,
            Statement::Call(_) => 2,
            _ => 3,
        };
        let last = self.statements.last();
        let is_new = last.is_some_and(|last| kind(&last.value) != kind(&statement));
        let lines = Vec::from_iter(is_new.then_some(Margin::Blank));
        self.statements.push(Item {
            notes: Notes::new(lines, None),
            ..item(statement)
        });
    }

    /// Adds the statements for an item that is not a net.
    fn item(&mut self, item: &'a FlatItem) {
        let (written, span) = match item {
            FlatItem::Line(line) => (self.line(&line.line), &line.span),
            FlatItem::Instance(instance) => (self.instance(instance), &instance.span),
            FlatItem::Reserve(reserve) => (self.reserve(&reserve.kind), &reserve.span),
            FlatItem::Prohibit(prohibit) => (self.prohibit(&prohibit.kind), &prohibit.span),
            FlatItem::Import(import) => (Err(no_text("an `import`", ELABORATE)), &import.span),
            FlatItem::Macro(source) => (Err(no_text("a macro", ELABORATE)), &source.span),
            FlatItem::Net(_) => return,
        };
        self.reporting(span.as_ref(), written);
    }

    fn line(&mut self, line: &Line) -> Written<()> {
        if let Some(set_feature) = &line.set_feature {
            let feature = Feature {
                set_feature: set_feature.clone(),
                annotations: line.annotations.clone(),
            };
            self.add(Statement::Feature(feature.into()));
        } else if !line.annotations.is_empty() {
            return Err(no_text(ANNOTATIONS, "Remove it"));
        }
        Ok(())
    }

    fn reserve(&mut self, kind: &ReserveKind) -> Written<()> {
        self.prohibit(&match kind.clone() {
            ReserveKind::Site(site) => ProhibitKind::Bel(site),
            ReserveKind::Wire(wire) => ProhibitKind::Wire(wire),
            ReserveKind::Region { from, to, except } if except.is_empty() => {
                ProhibitKind::Region { from, to }
            }
            ReserveKind::Region { .. } => {
                let way_out = "Prohibit smaller regions around the wires that stay free";
                return Err(no_text("`except`", way_out));
            }
        })
    }

    fn prohibit(&mut self, kind: &ProhibitKind) -> Written<()> {
        let argument = match kind {
            ProhibitKind::Bel(site) => {
                Argument::Expression(bel(self.device, self.device.site(site)?)?)
            }
            ProhibitKind::Wire(WireName { tile, wire: text }) => {
                Argument::Expression(wire(tile, text)?)
            }
            ProhibitKind::Pip(pip) => {
                let [start, to] = self.pip_ends(pip)?;
                let link = Link::Path;
                let hops = NonEmpty::new(Hop { link, to });
                Argument::Path(Path { start, hops })
            }
            ProhibitKind::Region { from, to } => {
                let corners = [from, to].map(|tile| named(tile).map(Argument::Expression));
                let [from, to] = corners;
                let call = Step::Call(Box::new(block([from?, to?])));
                Argument::Expression(named("region")?.with_step(located(call)))
            }
        };
        self.add(Statement::Call(Call {
            function: named("prohibit")?,
            arguments: block([argument]),
        }));
        Ok(())
    }

    fn instance(&mut self, instance: &'a Instance) -> Written<()> {
        let Place::Site(site_name) = &instance.place else {
            return Err(no_text("an instance of a macro", ELABORATE));
        };
        let site = self.device.site(site_name)?;
        let place = bel(self.device, site)?;
        let is_named = instance.name != *site_name;
        let target = is_named
            .then(|| self.names.define(&instance.name))
            .flatten();
        if is_named && target.is_none() {
            self.renamed.push(Renamed {
                kind: Hardware::Cell,
                name: instance.name.clone(),
                new_name: site_name.clone(),
            });
        }
        let cell = Cell {
            site,
            bel: target
                .clone()
                .map_or_else(|| place.clone(), Expression::from),
            name: match target {
                Some(_) => instance.name.clone(),
                None => site_name.clone(),
            },
        };
        self.cells.insert(&instance.name, cell);
        let mut entries = Vec::with_capacity(instance.statements.len());
        for statement in &instance.statements {
            let span = match statement {
                InstanceStatement::Line(line) => &line.span,
                InstanceStatement::Setting(setting) => &setting.span,
                InstanceStatement::Lut(lut) => &lut.span,
            };
            let entry = self.entry(statement, site).transpose();
            entries.extend(entry.and_then(|entry| self.reporting(span.as_ref(), entry)));
        }
        let configure = Configure {
            bel: place,
            entries: block(entries.into_iter().map(ConfigStatement::Entry)),
        };
        self.add(match target {
            Some(target) => Statement::Assign(Assign {
                target,
                value: Assigned::Configure(configure),
            }),
            None => Statement::Configure(configure),
        });
        Ok(())
    }

    /// `None` for a comment.
    fn entry(&self, statement: &InstanceStatement, site: SiteId) -> Written<Option<Entry>> {
        Ok(Some(match statement {
            InstanceStatement::Line(LineStatement { line, .. }) => {
                let Some(set_feature) = &line.set_feature else {
                    return match line.annotations.is_empty() {
                        true => Ok(None),
                        false => Err(no_text(ANNOTATIONS, "Remove it")),
                    };
                };
                let line = match self.has_other_meaning(set_feature.feature(), site) {
                    true => line.addressed(),
                    false => Cow::Borrowed(line),
                };
                feature_entry(&line)?
            }
            InstanceStatement::Setting(setting) => Entry {
                name: dotted(&setting.name)?,
                bits: None,
                value: Some(match &setting.value {
                    SettingValue::Option(option) if is_plain(option) => named(option)?,
                    SettingValue::Option(option) => {
                        located(ExpressionKind::Str(option.as_str().into()))
                    }
                    SettingValue::Number(value) => number(value.clone()),
                }),
                annotations: setting.annotations.clone(),
            },
            InstanceStatement::Lut(lut) => Entry {
                name: NonEmpty {
                    first: located(name(&lut.name)?),
                    rest: vec![located(name(&lut.output)?)],
                },
                bits: None,
                value: Some(function(&lut.function)?),
                annotations: lut.annotations.clone(),
            },
        }))
    }

    /// Whether `feature` with a value is the text of a setting or of a LUT equation.
    fn has_other_meaning(&self, feature: &str, bel: SiteId) -> bool {
        let is_output = feature.split_once('.').is_some_and(|(lut, output)| {
            let lut = self.device.lut(bel, lut);
            lut.is_ok_and(|lut| lut.outputs.iter().any(|known| known.name == output))
        });
        is_output || self.device.setting(bel, feature).is_ok()
    }

    /// The target for the name of `net`. A net without one is called after its driver.
    fn net_name(&mut self, net: &Net) -> Option<Target> {
        let driver = driver(net);
        let has_default = match &driver {
            Some(RouteStart::Constant(constant)) => {
                let is_constant = |statement: &&fasm::NetStatement| {
                    matches!(&statement.kind, Some(NetStatementKind::Route(route))
                        if matches!(route.start, RouteStart::Constant(_)))
                };
                let starts = net.statements.iter().filter(is_constant).count();
                starts <= 1 && net.name == constant.to_string()
            }
            Some(RouteStart::Pin(pin)) => net.name == pin.to_string(),
            Some(RouteStart::Wire(_)) | None => false,
        };
        if has_default {
            return None;
        }
        if let Some(target) = self.names.define(&net.name) {
            return Some(target);
        }
        let (target, new_name) = match driver? {
            RouteStart::Constant(constant) => {
                let mut free = constant_names(constant)
                    .filter_map(|name| Some((self.names.define(&name)?, name)));
                let (target, name) = free.next().expect("the numbers have no end");
                (Some(target), name)
            }
            RouteStart::Pin(pin) => {
                let cell = self.cells.get(&*pin.instance)?;
                (None, format!("{}.{}", cell.name, pin.name))
            }
            RouteStart::Wire(_) => return None,
        };
        self.renamed.push(Renamed {
            kind: Hardware::Net,
            name: net.name.clone(),
            new_name,
        });
        target
    }

    fn net(&mut self, net: &'a Net, target: Option<Target>) {
        let mut paths = Vec::with_capacity(net.statements.len());
        let tie = self.tie(net);
        paths.extend(self.reporting(net.span.as_ref(), tie).flatten());
        let has_paths = net.statements.iter().any(|statement| {
            let kind = statement.kind.as_ref();
            matches!(
                kind,
                Some(NetStatementKind::Pip(_) | NetStatementKind::Route(_))
            )
        });
        for statement in &net.statements {
            let Some(kind) = &statement.kind else {
                continue;
            };
            let path = self.path(kind, net, has_paths);
            paths.extend(self.reporting(statement.span.as_ref(), path).flatten());
        }
        let Some(target) = target else {
            for path in paths {
                self.add(Statement::Path(path));
            }
            return;
        };
        let value = match <[Path; 1]>::try_from(paths) {
            Ok([path]) => Assigned::Path(path),
            Err(paths) => Assigned::Paths(block(paths)),
        };
        self.add(Statement::Assign(Assign { target, value }));
    }

    /// The path for a statement of `net`, or `None` if another path says the same.
    fn path(&self, kind: &NetStatementKind, net: &Net, has_paths: bool) -> Written<Option<Path>> {
        let (start, link, to) = match kind {
            NetStatementKind::Route(route) => return self.route(route),
            NetStatementKind::Pip(pip) => {
                let [start, to] = self.pip_ends(pip)?;
                (start, Link::Path, to)
            }
            NetStatementKind::Outpin(pin) => {
                let is_start = |statement: &fasm::NetStatement| {
                    matches!(&statement.kind, Some(NetStatementKind::Route(route))
                        if route.start == RouteStart::Pin(pin.clone()))
                };
                if net.statements.iter().any(is_start) {
                    return Ok(None);
                }
                (self.pin(pin)?, Link::Path, self.pin_wire(pin)?)
            }
            NetStatementKind::Inpin(pin) if has_paths => {
                (self.pin_wire(pin)?, Link::Path, self.pin(pin)?)
            }
            NetStatementKind::Inpin(pin) => {
                let start = match driver(net) {
                    Some(RouteStart::Constant(constant)) => constant_text(constant),
                    Some(RouteStart::Pin(driver)) => self.pin(&driver)?,
                    Some(RouteStart::Wire(_)) | None => {
                        return Err(no_text("a net without a driver", "Give it one"));
                    }
                };
                (start, Link::Gap, self.pin(pin)?)
            }
        };
        let hops = NonEmpty::new(Hop { link, to });
        Ok(Some(Path { start, hops }))
    }

    /// The path from a constant to a wire that has it, for a net where only the header says
    /// that it is a constant.
    fn tie(&self, net: &Net) -> Written<Option<Path>> {
        let Some(constant) = net.constant else {
            return Ok(None);
        };
        for statement in &net.statements {
            let (tile, text) = match &statement.kind {
                Some(NetStatementKind::Route(route)) => match &route.start {
                    RouteStart::Constant(_) => return Ok(None),
                    RouteStart::Wire(WireName { tile, wire }) => (tile, wire),
                    RouteStart::Pin(_) => continue,
                },
                Some(NetStatementKind::Pip(PipName { tile, source, .. })) => (tile, source),
                _ => continue,
            };
            let found = self.device.wire(self.device.tile(tile)?, text)?;
            if self.device.tie_off(found) == Some(constant) {
                let (link, to) = (Link::Path, wire(tile, text)?);
                let hops = NonEmpty::new(Hop { link, to });
                let start = constant_text(constant);
                return Ok(Some(Path { start, hops }));
            }
        }
        Ok(None)
    }

    fn cell(&self, instance: &str) -> Written<&Cell> {
        let cell = self.cells.get(instance);
        cell.ok_or_else(|| {
            let name = instance.to_owned();
            Fault::UnknownInstance { name }.into()
        })
    }

    fn pin(&self, pin: &Pin) -> Written<Expression> {
        field(self.cell(&pin.instance)?.bel.clone(), &pin.name)
    }

    /// The wire at `pin`.
    fn pin_wire(&self, pin: &Pin) -> Written<Expression> {
        let found = self.device.pin(self.cell(&pin.instance)?.site, &pin.name)?;
        let WireName { tile, wire: text } = self.device.wire_name(found);
        wire(&tile, &text)
    }

    fn pip_ends(&self, pip: &PipName) -> Written<[Expression; 2]> {
        Ok([
            wire(&pip.tile, &pip.source)?,
            self.wire_after(&pip.tile, &pip.destination)?,
        ])
    }

    /// A wire of the same tile as the last one, whose name is enough unless the text gives it a
    /// value.
    fn wire_after(&self, tile: &str, text: &str) -> Written<Expression> {
        match self.names.roots.contains(text) {
            true => wire(tile, text),
            false => named(text),
        }
    }

    /// `None` for a route without a hop.
    fn route(&self, route: &Route) -> Written<Option<Path>> {
        let mut last_tile = None;
        let start = match &route.start {
            RouteStart::Pin(pin) => self.pin(pin)?,
            RouteStart::Constant(constant) => constant_text(*constant),
            RouteStart::Wire(WireName { tile, wire: text }) => {
                last_tile = Some(tile.as_str());
                wire(tile, text)?
            }
        };
        let mut hops = Vec::with_capacity(route.hops.len());
        for fasm::Hop { link, step } in &route.hops {
            let to = match step {
                fasm::Step::Pin(pin) => self.pin(pin)?,
                fasm::Step::Wire { tile, wire: text } => {
                    let tile = tile.as_deref().or(last_tile);
                    let tile = tile.ok_or_else(|| {
                        let wire = text.clone();
                        Box::from(Fault::StepWithoutTile { wire })
                    })?;
                    match last_tile.replace(tile) == Some(tile) {
                        true => self.wire_after(tile, text)?,
                        false => wire(tile, text)?,
                    }
                }
                fasm::Step::Through { site, entry, exit } => {
                    let bel = bel(self.device, self.device.site(site)?)?;
                    let to = field(bel.clone(), entry)?;
                    hops.push(Hop { link: *link, to });
                    let (link, to) = (Link::Path, field(bel, exit)?);
                    hops.push(Hop { link, to });
                    continue;
                }
                fasm::Step::Ends(_) => return Err(no_text("a path with several ends", ELABORATE)),
            };
            hops.push(Hop { link: *link, to });
        }
        Ok(non_empty(hops).map(|hops| Path { start, hops }))
    }
}

/// The pin or the constant that a statement of `net` names as its driver.
fn driver(net: &Net) -> Option<RouteStart> {
    let named = net
        .statements
        .iter()
        .filter_map(|statement| match statement.kind.as_ref()? {
            NetStatementKind::Outpin(pin) => Some(RouteStart::Pin(pin.clone())),
            NetStatementKind::Route(route) => match &route.start {
                RouteStart::Wire(_) => None,
                start => Some(start.clone()),
            },
            NetStatementKind::Inpin(_) | NetStatementKind::Pip(_) => None,
        });
    (net.constant
        .map(RouteStart::Constant)
        .into_iter()
        .chain(named))
    .next()
}

fn constant_text(constant: Constant) -> Expression {
    let value = fasm::Value {
        bits: u8::from(constant == Constant::Vcc).into(),
        format: ValueFormat::Binary,
    };
    number(Number::new(value, Some(1)).expect("one bit fits"))
}

/// The names of a feature or a setting, which have dots between them.
fn dotted(text: &str) -> Written<NonEmpty<Located<Name>>> {
    let names = text.split('.').map(|part| name(part).map(located));
    let names = names.collect::<Written<_>>()?;
    Ok(non_empty(names).expect("a text has at least one part"))
}

/// A plain number that does not fit an `Int` gets a base.
fn number(number: Number) -> Expression {
    let value = number.value();
    if value.format != ValueFormat::Plain {
        return located(ExpressionKind::Value(number.into()));
    }
    let int = i64::try_from(&value.bits);
    located(int.map(ExpressionKind::Int).unwrap_or_else(|_| {
        let value = fasm::Value {
            format: ValueFormat::Hex,
            ..value.clone()
        };
        let number = Number::new(value, None).expect("a value without a width is valid");
        ExpressionKind::Value(number.into())
    }))
}

fn feature_entry(line: &Line) -> Written<Entry> {
    let set_feature = line.set_feature.as_ref().expect("the line has a feature");
    let bits = set_feature.address().map(|address| match address.high() {
        Some(_) => EntryBits::Range(address),
        None => EntryBits::Index(located(ExpressionKind::Int(address.low().into()))),
    });
    let value = set_feature.value().map(|value| {
        let width = (value.format != ValueFormat::Plain).then(|| set_feature.width());
        let value = Number::new(value.clone(), width);
        number(value.expect("the value of a feature fits its bits"))
    });
    Ok(Entry {
        name: dotted(set_feature.feature())?,
        bits,
        value,
        annotations: line.annotations.clone(),
    })
}

fn function(function: &fasm::Expression) -> Written<Expression> {
    let mut operands = Vec::new();
    let operand = |operands: &mut Vec<_>| operands.pop().expect("the operands come first");
    for part in function.postorder() {
        let written = match part {
            fasm::Expression::Constant(false) => constant_text(Constant::Gnd),
            fasm::Expression::Constant(true) => constant_text(Constant::Vcc),
            fasm::Expression::Input(input) => named(input)?,
            fasm::Expression::Not(_) => {
                let of = operand(&mut operands);
                located(ExpressionKind::Unary(UnaryOperator::Not, Box::new(of)))
            }
            fasm::Expression::And(..) | fasm::Expression::Xor(..) | fasm::Expression::Or(..) => {
                let operator = match part {
                    fasm::Expression::And(..) => BinaryOperator::And,
                    fasm::Expression::Xor(..) => BinaryOperator::Xor,
                    _ => BinaryOperator::Or,
                };
                let right = operand(&mut operands);
                Expression::binary(operand(&mut operands), operator, right)
            }
        };
        operands.push(written);
    }
    Ok(operand(&mut operands))
}
