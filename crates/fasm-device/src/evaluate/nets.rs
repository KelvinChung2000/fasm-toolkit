use super::fault::{Hardware, Meaning, ProgramFault, Role};
use super::hardware::{Cell, Part, Parts};
use super::values::{NetId, Value};
use super::{Evaluated, Evaluator, NamePlace, Place, Reported};
use crate::device::PinId;
use crate::route_reader::way_in;
use crate::{
    Constant, Device, Fault, NodeId, PinDirection, PipId, SiteId, Through, TileId, WireId,
};
use fasm::language::{Expression, ExpressionKind, Hop, Name, Path, TextRange};
use fasm::{
    Instance, Item, Link, Net, NetStatement, NetStatementKind, Route, RouteStart, Span, WireName,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::iter;
use std::rc::Rc;

/// The paths of one statement.
pub(super) struct NetText {
    name: Option<NetName>,
    paths: Vec<PathText>,
    span: Option<Span>,
}

struct NetName {
    text: Rc<str>,
    place: NamePlace,
}

/// A path with one end.
struct PathText {
    start: Start,
    steps: Vec<(Link, Step)>,
    span: Option<Span>,
}

#[derive(Clone, Copy)]
enum Start {
    Driver(Driver),
    Wire(WireId),
    /// The net of a statement above, by its place in [`Parts::nets`].
    Net(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Driver {
    Pin(PinId),
    Constant(Constant),
}

#[derive(Clone, Copy)]
enum Step {
    Pin(PinId),
    Wire(WireId),
    /// A PIP through the inside of a Bel.
    Through(PipId),
}

impl Step {
    /// The wires where the step enters and leaves.
    fn wires(self, device: &Device) -> [WireId; 2] {
        match self {
            Self::Pin(pin) => [device.pin_wire(pin); 2],
            Self::Wire(wire) => [wire; 2],
            Self::Through(pip) => device.endpoints(pip).into(),
        }
    }
}

/// A path up to one of its steps.
#[derive(Clone)]
struct OpenPath {
    start: Start,
    steps: Vec<(Link, Step)>,
    /// The tile of the last wire.
    tile: Option<TileId>,
    /// The input pin where the path is, from which it can go through a Bel.
    input: Option<PinId>,
    /// The last wire and the number of steps up to it, where the paths to the other items of a
    /// list start.
    last_wire: Option<(WireId, usize)>,
}

impl OpenPath {
    fn at(start: Start) -> Self {
        Self {
            start,
            steps: Vec::new(),
            tile: None,
            input: None,
            last_wire: None,
        }
    }

    fn start_at_wire(wire: WireId) -> Self {
        Self {
            last_wire: Some((wire, 0)),
            ..Self::at(Start::Wire(wire))
        }
    }

    fn wire(&mut self, link: Link, wire: WireId, device: &Device) {
        self.steps.push((link, Step::Wire(wire)));
        self.tile = Some(device.tile_of(wire));
        self.input = None;
        self.last_wire = Some((wire, self.steps.len()));
    }

    fn through(&mut self, link: Link, pip: PipId) {
        self.steps.push((link, Step::Through(pip)));
        self.input = None;
    }

    /// The path from the last wire on, or from the start.
    fn branch(&self) -> Self {
        let Some((wire, count)) = self.last_wire else {
            return self.clone();
        };
        Self {
            start: Start::Wire(wire),
            steps: self.steps[count..].to_vec(),
            ..self.clone()
        }
    }
}

/// The names for a net that several paths start at a constant.
pub(super) fn constant_names(constant: Constant) -> impl Iterator<Item = String> {
    let name = constant.keyword();
    iter::once(name.to_owned()).chain((2..).map(move |number| format!("{name}_{number}")))
}

/// `1'b0` or `1'b1`.
fn constant(value: &Value<'_>) -> Option<Constant> {
    match value {
        Value::Bits(number) if number.width() == Some(1) => {
            Some(match number.value().bits.bit(0) {
                false => Constant::Gnd,
                true => Constant::Vcc,
            })
        }
        _ => None,
    }
}

/// The steps that a net takes besides that of its statement.
const STEPS_OF_A_NET: usize = 3;

const STEPS: &str = "a Pin, a Wire or a Pip";

impl<'a> Evaluator<'a> {
    /// The net of the paths in one statement.
    pub(super) fn net(
        &mut self,
        place: Option<&Place<'a>>,
        paths: impl IntoIterator<Item = (&'a Path, TextRange)>,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        self.allow_hardware("a path", range)?;
        if self.is_repeated() {
            self.work(STEPS_OF_A_NET, range)?;
        }
        let mut texts = Vec::new();
        let mut result = Ok(());
        for (path, range) in paths {
            result = result.and(self.path(path, range, &mut texts));
        }
        result?;
        let net = NetId(self.outer_nets + self.parts.nets.len());
        let name = place.map(|place| NetName {
            text: place.full.clone(),
            place: place.name.clone(),
        });
        let span = self.span(range);
        self.parts.nets.push(NetText {
            name,
            paths: texts,
            span,
        });
        self.parts.items.push(Part::Net(self.parts.nets.len() - 1));
        Ok(Value::Net(net))
    }

    /// Adds `path` to `texts`, once for each item of a list at its end.
    fn path(
        &mut self,
        path: &'a Path,
        range: TextRange,
        texts: &mut Vec<PathText>,
    ) -> Evaluated<()> {
        let span = self.span(range);
        let start = self.path_item(&path.start, None)?;
        let mut open = self.open_path(&start, path.start.range)?;
        open.steps.reserve_exact(path.hops.rest.len() + 1);
        let last = path.hops.last();
        for hop in path.hops.iter() {
            let Hop { link, to } = hop;
            let value = self.path_item(to, open.tile)?;
            if self.look.is_some()
                && let (Some((from, _)), Value::Wire(to_wire)) = (open.last_wire, &value)
            {
                self.note_way(from, *to_wire, to);
            }
            let Value::List(list) = value else {
                self.add_step(&mut open, *link, &value, to.range)?;
                continue;
            };
            if !std::ptr::eq(hop, last) {
                return Err(self.report(to.range, ProgramFault::ListInsidePath));
            }
            if self.is_repeated() {
                self.work(list.steps(self.device), to.range)?;
            }
            let branch = open.branch();
            let mut next = Some(open);
            for value in list.values(self.device) {
                let mut path = next.take().unwrap_or_else(|| branch.clone());
                self.add_step(&mut path, *link, &value, to.range)?;
                let OpenPath { start, steps, .. } = path;
                let span = span.clone();
                texts.push(PathText { start, steps, span });
            }
            return match next {
                Some(_) => Err(self.report(to.range, ProgramFault::EmptyEnd)),
                None => Ok(()),
            };
        }
        let OpenPath { start, steps, .. } = open;
        texts.push(PathText { start, steps, span });
        Ok(())
    }

    fn open_path(&mut self, value: &Value<'a>, range: TextRange) -> Evaluated<OpenPath> {
        let device = self.device;
        Ok(match value {
            Value::Pin(pin) => match device.pin_direction(*pin) {
                PinDirection::Output => OpenPath::at(Start::Driver(Driver::Pin(*pin))),
                PinDirection::Input => OpenPath {
                    input: Some(*pin),
                    ..OpenPath::start_at_wire(device.pin_wire(*pin))
                },
            },
            Value::Wire(wire) => OpenPath {
                tile: Some(device.tile_of(*wire)),
                ..OpenPath::start_at_wire(*wire)
            },
            Value::Pip(pip) => {
                let mut path = OpenPath::start_at_wire(device.endpoints(*pip).0);
                self.add_pip(&mut path, Link::Path, *pip);
                path
            }
            Value::Net(net) => match net.0.checked_sub(self.outer_nets) {
                Some(statement) => OpenPath::at(Start::Net(statement)),
                None => return Err(self.report(range, ProgramFault::OuterNet)),
            },
            Value::List(_) => return Err(self.report(range, ProgramFault::ListInsidePath)),
            other => match constant(other) {
                Some(constant) => OpenPath::at(Start::Driver(Driver::Constant(constant))),
                None => {
                    let expected = "a Pin, a Wire, a Pip, a Net, `1'b0` or `1'b1` at the start";
                    return Err(self.wrong_type(range, Role::PathItem, expected, other));
                }
            },
        })
    }

    /// Adds the PIP after the wire where it starts.
    fn add_pip(&self, path: &mut OpenPath, link: Link, pip: PipId) {
        match self.device.site_through(pip) {
            Some(_) => path.through(link, pip),
            None => path.wire(link, self.device.endpoints(pip).1, self.device),
        }
    }

    fn add_step(
        &mut self,
        path: &mut OpenPath,
        link: Link,
        value: &Value<'a>,
        range: TextRange,
    ) -> Evaluated<()> {
        let device = self.device;
        match value {
            Value::Wire(wire) => path.wire(link, *wire, device),
            Value::Pip(pip) => {
                if device.site_through(*pip).is_none() {
                    path.wire(link, device.endpoints(*pip).0, device);
                    self.add_pip(path, Link::Path, *pip);
                } else {
                    path.through(link, *pip);
                }
            }
            Value::Pin(pin) => {
                let input = path.input.take();
                let is_input = device.pin_direction(*pin) == PinDirection::Input;
                match input.filter(|input| !is_input && input.site == pin.site) {
                    Some(input) if link == Link::Path => {
                        let pip = self.pip_through(input, *pin);
                        let pip = self.reporting(range, pip.map_err(|fault| *fault))?;
                        let is_last = |step: &&mut (Link, Step)| matches!(step.1, Step::Pin(_));
                        match path.steps.last_mut().filter(is_last) {
                            Some((_, step)) => *step = Step::Through(pip),
                            None => path.through(link, pip),
                        }
                    }
                    _ => {
                        path.steps.push((link, Step::Pin(*pin)));
                        path.input = is_input.then_some(*pin);
                    }
                }
            }
            other => {
                return Err(match constant(other) {
                    Some(_) => self.report(range, ProgramFault::ConstantInsidePath),
                    None => self.wrong_type(range, Role::PathItem, STEPS, other),
                });
            }
        }
        Ok(())
    }

    /// The PIP from `input` through its Bel to `output`.
    fn pip_through(&self, input: PinId, output: PinId) -> Result<PipId, Box<Fault>> {
        let device = self.device;
        let [from, to] = [input, output].map(|pin| device.pin_wire(pin));
        let pip = device.pip(from, to).ok();
        let pip = pip.filter(|&pip| device.site_through(pip) == Some(input.site));
        pip.ok_or_else(|| {
            let fault = Fault::NoPathThrough {
                through: Through {
                    site: device.site_name(input.site).to_owned(),
                    entry: device.pin_name(input).to_owned(),
                    exit: device.pin_name(output).to_owned(),
                },
                known: device.paths_through(input.site),
            };
            fault.into()
        })
    }

    /// An item of a path. After a wire of `tile`, a name alone can be another wire there.
    fn path_item(
        &mut self,
        expression: &'a Expression,
        tile: Option<TileId>,
    ) -> Evaluated<Value<'a>> {
        match (&expression.value, tile) {
            (ExpressionKind::Name(name), Some(tile)) => {
                match self.wire_after(name, tile, expression.range)? {
                    Some(wire) => {
                        let value = Value::Wire(wire);
                        if self.look.is_some() {
                            self.note_name(name, expression.range, Some(&value));
                        }
                        Ok(value)
                    }
                    None => self.expression(expression),
                }
            }
            (ExpressionKind::List(block), Some(_)) => {
                let items = block.items.iter();
                let items: Vec<_> = items
                    .map(|item| self.path_item(&item.value, tile))
                    .collect();
                Ok(items.into_iter().collect::<Evaluated<Vec<_>>>()?.into())
            }
            _ => self.expression(expression),
        }
    }

    /// The wire of `tile` called `name`, or `None` if `name` is a value.
    fn wire_after(
        &mut self,
        name: &'a Name,
        tile: TileId,
        range: TextRange,
    ) -> Evaluated<Option<WireId>> {
        let device = self.device;
        let text = name.as_str();
        let wire = device.wire(tile, text).ok();
        match (self.lookup(text).is_some(), wire) {
            (false, Some(wire)) => Ok(Some(wire)),
            (true, None) => Ok(None),
            (true, Some(wire)) => {
                let fault = ProgramFault::AmbiguousName {
                    name: text.to_owned(),
                    other: Meaning::Wire(device.wire_name(wire)),
                };
                Err(self.report(range, fault))
            }
            (false, None) if super::taken(text, device).is_some() => Ok(None),
            (false, None) if self.is_partial() => Err(Reported),
            (false, None) => {
                let unknown = super::library::wire_of(device, tile, text);
                let fault = unknown.expect_err("the tile does not have the wire");
                Err(self.report(range, *fault))
            }
        }
    }

    /// The value of a path between the brackets of a call, which must be one PIP.
    pub(super) fn path_argument(
        &mut self,
        path: &'a Path,
        range: TextRange,
    ) -> Evaluated<Value<'a>> {
        let start = self.path_item(&path.start, None)?;
        let hop = &path.hops.first;
        if let Value::Wire(from) = start
            && hop.link == Link::Path
            && path.hops.rest.is_empty()
            && let Value::Wire(to) = self.path_item(&hop.to, Some(self.device.tile_of(from)))?
        {
            let pip = self.device.pip(from, to);
            return self.reporting(range, pip).map(Value::Pip);
        }
        Err(self.report(range, ProgramFault::PathArgument))
    }
}

/// The statements that make one net, by the first of them.
struct Groups(Vec<usize>);

impl Groups {
    fn first(&mut self, statement: usize) -> usize {
        let mut place = statement;
        while self.0[place] != place {
            self.0[place] = self.0[self.0[place]];
            place = self.0[place];
        }
        place
    }

    fn join(&mut self, one: usize, other: usize) {
        let (one, other) = (self.first(one), self.first(other));
        self.0[one.max(other)] = one.min(other);
    }
}

/// Names each net without a name that several paths start at a constant. The text of a flat
/// design needs a name for the net, because each constant without one starts its own net.
fn name_constants(
    nets: &[NetText],
    groups: &mut Groups,
    cells: &FxHashMap<SiteId, Cell>,
    names: &mut [Option<Rc<str>>],
) {
    let mut used: Option<FxHashSet<Rc<str>>> = None;
    for (index, net) in nets.iter().enumerate() {
        let mut constants = net.paths.iter().filter_map(|path| match path.start {
            Start::Driver(Driver::Constant(constant)) => Some(constant),
            _ => None,
        });
        let first = groups.first(index);
        let (Some(constant), Some(_), None) = (constants.next(), constants.next(), &names[first])
        else {
            continue;
        };
        let used = used.get_or_insert_with(|| {
            let cells = cells.values().map(|cell| cell.name.clone());
            names.iter().flatten().cloned().chain(cells).collect()
        });
        let mut free = constant_names(constant).map(Rc::<str>::from);
        names[first] = free.find(|name| used.insert(name.clone()));
    }
}

/// The driver of a net and the path that names it.
type Drivers<'p> = Vec<Option<(Driver, &'p PathText)>>;

impl<'a> Evaluator<'a> {
    /// The items of the flat design. The nets come last, because its text can only use a cell
    /// below the line that defines it.
    pub(super) fn items(&mut self) -> Vec<Item> {
        let Parts {
            items,
            mut cells,
            nets,
            ..
        } = std::mem::take(&mut self.parts);
        let used = self.used_bels(&nets, &mut cells);
        let mut groups = self.groups(&nets);
        let drivers = self.drivers(&nets, &mut groups);
        let mut names = self.net_names(&nets, &mut groups);
        self.reach_every_start(&nets, &mut groups, &drivers);
        if !self.found.is_empty() {
            return Vec::new();
        }
        name_constants(&nets, &mut groups, &cells, &mut names);
        let mut flat: Vec<_> = nets.iter().map(|_| None).collect();
        for (index, net) in nets.iter().enumerate() {
            let first = groups.first(index);
            let (driver, _) = drivers[first].expect("a net without a driver is a fault");
            let NetText { paths, .. } = net;
            let flat = flat[first].get_or_insert_with(|| Net {
                name: match &names[first] {
                    Some(name) => name.to_string(),
                    None => self.default_name(driver, &cells),
                },
                constant: None,
                comment: None,
                statements: Vec::with_capacity(paths.len()),
                closing_comment: None,
                span: net.span.clone(),
            });
            let statements = paths.iter().map(|path| NetStatement {
                kind: Some(NetStatementKind::Route(self.route(path, driver, &cells))),
                comment: None,
                span: path.span.clone(),
            });
            flat.statements.extend(statements);
        }
        let device = self.device;
        let cell = |bel, statements| {
            let Cell { name, span } = &cells[&bel];
            Item::Instance(Instance {
                name: name.to_string(),
                kind: device.site_type(bel).to_owned(),
                site: device.site_name(bel).to_owned(),
                comment: None,
                statements,
                closing_comment: None,
                span: span.clone(),
            })
        };
        let mut others = Vec::with_capacity(items.len() + used.len());
        let mut made = Vec::new();
        for part in items {
            match part {
                Part::Line(line) => others.push(Item::Line(line)),
                Part::Prohibit(prohibit) => others.push(Item::Prohibit(prohibit)),
                Part::Cell(bel, statements) => others.push(cell(bel, statements)),
                Part::Net(net) => made.extend(flat[net].take().map(Item::Net)),
            }
        }
        others.extend(used.into_iter().map(|bel| cell(bel, Vec::new())));
        others.append(&mut made);
        others
    }

    /// Adds a cell for each Bel that a path uses and nothing configures.
    fn used_bels(&self, nets: &[NetText], cells: &mut FxHashMap<SiteId, Cell>) -> Vec<SiteId> {
        let mut used = Vec::new();
        for path in nets.iter().flat_map(|net| &net.paths) {
            let start = match path.start {
                Start::Driver(Driver::Pin(pin)) => Some(pin),
                _ => None,
            };
            let ends = path.steps.iter().filter_map(|(_, step)| match step {
                Step::Pin(pin) => Some(*pin),
                Step::Wire(_) | Step::Through(_) => None,
            });
            for PinId { site: bel, .. } in start.into_iter().chain(ends) {
                cells.entry(bel).or_insert_with(|| {
                    used.push(bel);
                    Cell {
                        name: self.device.site_name(bel).into(),
                        span: path.span.clone(),
                    }
                });
            }
        }
        used
    }

    /// Joins the statements that have one driver, start at one net or start at a wire of a net.
    fn groups(&self, nets: &[NetText]) -> Groups {
        let mut groups = Groups((0..nets.len()).collect());
        let mut net_of: FxHashMap<PinId, usize> = FxHashMap::default();
        for (index, net) in nets.iter().enumerate() {
            for path in &net.paths {
                match path.start {
                    Start::Driver(Driver::Pin(pin)) => {
                        let first = *net_of.entry(pin).or_insert(index);
                        groups.join(first, index);
                    }
                    Start::Net(net) => groups.join(net, index),
                    Start::Driver(Driver::Constant(_)) | Start::Wire(_) => {}
                }
            }
        }
        let mut is_driven = vec![false; nets.len()];
        for (index, net) in nets.iter().enumerate() {
            let has_driver = |path: &PathText| matches!(path.start, Start::Driver(_));
            is_driven[groups.first(index)] |= net.paths.iter().any(has_driver);
        }
        let open: Vec<_> = (0..nets.len())
            .filter(|&index| !is_driven[groups.first(index)])
            .collect();
        if open.is_empty() {
            return groups;
        }
        let device = self.device;
        let mut net_at: FxHashMap<NodeId, usize> = FxHashMap::default();
        for (index, net) in nets.iter().enumerate() {
            for path in &net.paths {
                let start = match path.start {
                    Start::Driver(Driver::Pin(pin)) => Some(device.pin_wire(pin)),
                    _ => None,
                };
                let steps = path.steps.iter().flat_map(|(_, step)| step.wires(device));
                for wire in start.into_iter().chain(steps) {
                    net_at.entry(device.node(wire)).or_insert(index);
                }
            }
        }
        for index in open {
            for path in &nets[index].paths {
                let Start::Wire(start) = path.start else {
                    continue;
                };
                let is_reached = |wire| net_at.contains_key(&device.node(wire));
                if let Some(way) = way_in(device, start, is_reached) {
                    let reached = way.first().map_or(start, |&pip| device.endpoints(pip).0);
                    groups.join(net_at[&device.node(reached)], index);
                }
            }
        }
        groups
    }

    fn drivers<'p>(&mut self, nets: &'p [NetText], groups: &mut Groups) -> Drivers<'p> {
        let mut drivers: Drivers<'p> = vec![None; nets.len()];
        for (index, net) in nets.iter().enumerate() {
            let first = groups.first(index);
            for path in &net.paths {
                let Start::Driver(driver) = path.start else {
                    continue;
                };
                let (known, _) = *drivers[first].get_or_insert((driver, path));
                if known != driver {
                    let text = |driver| match driver {
                        Driver::Pin(pin) => self.device.pin_text(pin),
                        Driver::Constant(constant) => constant.to_string(),
                    };
                    let fault = ProgramFault::TwoDrivers {
                        first: text(known),
                        second: text(driver),
                    };
                    self.report_at(path.span.as_ref(), fault);
                    break;
                }
            }
        }
        drivers
    }

    /// The driver of each statement with paths, as a pin or a constant.
    pub(super) fn driver_texts(&mut self) -> Vec<Option<String>> {
        let nets = std::mem::take(&mut self.parts.nets);
        let mut groups = self.groups(&nets);
        let drivers = self.drivers(&nets, &mut groups);
        let text = |driver| match driver {
            Driver::Pin(pin) => self.device.pin_text(pin),
            Driver::Constant(constant) => constant.to_string(),
        };
        (0..nets.len())
            .map(|net| drivers[groups.first(net)].map(|(driver, _)| text(driver)))
            .collect()
    }

    /// The name of each net that has one, at the place of its first statement.
    fn net_names(&mut self, nets: &[NetText], groups: &mut Groups) -> Vec<Option<Rc<str>>> {
        let mut names: Vec<Option<(&NetText, &NetName)>> = vec![None; nets.len()];
        let mut net_of: FxHashMap<&str, (usize, &NetText, usize)> = FxHashMap::default();
        for (index, net) in nets.iter().enumerate() {
            let Some(name) = &net.name else { continue };
            let first = groups.first(index);
            let (other_net, other) = *names[first].get_or_insert((net, name));
            let known = (first, net, name.place.frame.number);
            let (owner, owner_net, call) = *net_of.entry(&name.text).or_insert(known);
            let place_of = |net: &NetText| {
                let span = net.span.as_ref();
                span.map(|span| self.sources().locate(span))
            };
            let fault = if owner != first {
                ProgramFault::SharedName {
                    kind: Hardware::Net,
                    name: name.text.to_string(),
                    other: place_of(owner_net),
                    in_loop: name.place.loop_name(call).map(str::to_owned),
                }
            } else if other.text != name.text {
                ProgramFault::TwoNetNames {
                    name: name.text.to_string(),
                    other: other.text.to_string(),
                    place: place_of(other_net),
                }
            } else {
                continue;
            };
            self.report_at(net.span.as_ref(), fault);
        }
        let texts = names
            .into_iter()
            .map(|name| name.map(|(_, name)| name.text.clone()));
        texts.collect()
    }

    /// Reports the nets without a driver, unless another fault can be the reason.
    fn reach_every_start(&mut self, nets: &[NetText], groups: &mut Groups, drivers: &Drivers<'_>) {
        if !self.found.is_empty() {
            return;
        }
        let mut known = FxHashSet::default();
        for (index, net) in nets.iter().enumerate() {
            let first = groups.first(index);
            if drivers[first].is_some() || !known.insert(first) {
                continue;
            }
            let start = net.paths.iter().find_map(|path| match path.start {
                Start::Wire(wire) => Some((wire, path)),
                Start::Driver(_) | Start::Net(_) => None,
            });
            let (wire, path) = start.expect("the first statement of an open net starts at a wire");
            let wire = self.device.wire_name(wire);
            self.report_at(path.span.as_ref(), ProgramFault::NoNetAtWire { wire });
        }
    }

    /// The name of a net without one, which is that of its driver.
    fn default_name(&self, driver: Driver, cells: &FxHashMap<SiteId, Cell>) -> String {
        match driver {
            Driver::Pin(pin) => self.flat_pin(pin, cells).to_string(),
            Driver::Constant(constant) => constant.to_string(),
        }
    }

    fn flat_pin(&self, pin: PinId, cells: &FxHashMap<SiteId, Cell>) -> fasm::Pin {
        fasm::Pin {
            instance: cells[&pin.site].name.to_string(),
            name: self.device.pin_name(pin).to_owned(),
        }
    }

    fn route(&self, path: &PathText, driver: Driver, cells: &FxHashMap<SiteId, Cell>) -> Route {
        let device = self.device;
        let mut last_tile = None;
        let start = match (path.start, driver) {
            (Start::Wire(wire), _) => {
                last_tile = Some(device.tile_of(wire));
                RouteStart::Wire(device.wire_name(wire))
            }
            (Start::Driver(_) | Start::Net(_), Driver::Pin(pin)) => {
                RouteStart::Pin(self.flat_pin(pin, cells))
            }
            (Start::Driver(_) | Start::Net(_), Driver::Constant(constant)) => {
                RouteStart::Constant(constant)
            }
        };
        let hops = path.steps.iter().map(|&(link, step)| {
            let step = match step {
                Step::Pin(pin) => fasm::Step::Pin(self.flat_pin(pin, cells)),
                Step::Wire(wire) => {
                    let WireName { tile, wire: name } = device.wire_name(wire);
                    let new = device.tile_of(wire);
                    let is_new = last_tile.replace(new) != Some(new);
                    fasm::Step::Wire {
                        tile: is_new.then_some(tile),
                        wire: name,
                    }
                }
                Step::Through(pip) => {
                    let through = device.path_through(pip);
                    let Through { site, entry, exit } =
                        through.expect("the PIP passes through a Bel");
                    fasm::Step::Through { site, entry, exit }
                }
            };
            fasm::Hop { link, step }
        });
        let hops = hops.collect();
        Route { start, hops }
    }
}
