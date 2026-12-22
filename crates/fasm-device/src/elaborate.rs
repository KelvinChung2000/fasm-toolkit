use crate::compile::{check, check_site_type};
use crate::fault::{Faults, Location, Sources, settled, settled_but_open, sorted};
use crate::macros::{
    Macros, Part, anchor_of, copy_names, macro_statement, parts_of_macro, ports_of,
};
use crate::relocation::{OutsideGrid, Relocation, SiteMisfit, WireMisfit};
use crate::route_reader::{self, Position, way_in};
use crate::route_writer::{End, Track, hops, through_step};
use crate::{DesignError, Device, Diagnostic, Fault, PinDirection, PortWire, SiteId, WireId};
use fasm::{
    Chain, CopyId, CopyRef, Design, FileId, Hop, Instance, InstanceStatement, Item, Link, Macro,
    MacroItem, Net, NetStatement, NetStatementKind, Pin, PipName, PlacedCopy, Placement, Port,
    PortPlace, PortRef, Route, RouteStart, Span, Step, Version, WireName,
};
use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::iter;

/// A design whose macros are written out.
pub(crate) struct Elaborated<'a> {
    pub(crate) design: Cow<'a, Design>,
    /// The net of the text or of a macro that each net of `design` comes from.
    pub(crate) sources: Vec<&'a Net>,
    /// A design for each macro that nothing places, at the place where it is written. Its nets
    /// keep the ports that need a driver.
    pub(crate) unplaced: Vec<Design>,
    /// The faults of the chains that are not closed.
    pub(crate) open: Vec<Diagnostic>,
    /// The wires of the ports of all copies.
    pub(crate) ports: Vec<WireId>,
    /// The routes with a gap in `design`.
    pub(crate) gaps: Vec<GapRoute<'a>>,
    /// The `inpin` statements of the text that `design` has as a route with a gap, also those of
    /// a macro that nothing places.
    pub(crate) open_pins: HashSet<ByAddress<'a, NetStatement>>,
    /// The pairs of ports whose chains are not closed.
    pub(crate) pairs: Vec<OpenPair<'a>>,
}

/// A route with a gap that is written out.
pub(crate) struct GapRoute<'a> {
    /// The statement in the design or in a macro that the route comes from.
    pub(crate) source: &'a NetStatement,
    /// The names of the route at its new place. It has the hops of `source` up to its last one,
    /// which can stand for several ports.
    pub(crate) route: Route,
    pub(crate) relocation: Relocation,
    /// The place of its net among the nets of the design.
    pub(crate) net: usize,
    /// The full name of the copy, or `None` outside a copy.
    pub(crate) copy: Option<String>,
    pub(crate) span: Option<Span>,
}

/// Two ports that a chain should join. A route can lead from the first to the second.
pub(crate) struct OpenPair<'a> {
    pub(crate) chain: &'a Chain,
    pub(crate) ends: [PortRef; 2],
    pub(crate) joins: Joins<'a>,
}

/// The net where the route of an [`OpenPair`] belongs.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Joins<'a> {
    /// A net that names one of the ports, or a port that other pairs join to them.
    Net(ByAddress<'a, Net>),
    /// A new net for all pairs of the same design or macro with this number.
    New(usize),
}

/// Two parts of a design are the same if they are at one address.
pub(crate) struct ByAddress<'a, T>(pub(crate) &'a T);

impl<T> Clone for ByAddress<'_, T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> Copy for ByAddress<'_, T> {}

impl<T> PartialEq for ByAddress<'_, T> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0)
    }
}

impl<T> Eq for ByAddress<'_, T> {}

impl<T> Hash for ByAddress<'_, T> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        std::ptr::from_ref(self.0).hash(state);
    }
}

impl Elaborated<'_> {
    /// Fails if a chain is not closed.
    pub(crate) fn closed(self) -> Result<Self, DesignError> {
        settled(self.open)?;
        Ok(Self {
            open: Vec::new(),
            ..self
        })
    }
}

/// `design` with the parts of each copy and of each included file in the place of its `place` or
/// `include`. The result has no macros, ports or chains, and is `design` itself if that has none.
///
/// Fails with every name, site and wire that a copy cannot have, and every open port or chain.
/// With a `place` or an `include`, each `reserve` is left out. If there is one, the design must compile.
pub fn elaborate<'a>(design: &'a Design, device: &Device) -> Result<Cow<'a, Design>, DesignError> {
    if (design.items.iter()).all(|item| macro_statement(item).is_none()) {
        check_parts(design, device)?;
        return Ok(Cow::Borrowed(design));
    }
    let elaborated = write_out_with(design, device, OpenPins::AsWritten)?.closed()?;
    let has_other_parts =
        (design.items.iter()).any(|item| matches!(item, Item::Include(_) | Item::Place(_)));
    let is_reserve = |item: &Item| matches!(item, Item::Reserve(_));
    if !has_other_parts || !elaborated.design.items.iter().any(is_reserve) {
        return Ok(elaborated.design);
    }
    let with_gaps = write_out(design, device)?;
    check(&with_gaps, device, design.version(), drop)?.closed()?;
    let mut flat = elaborated.design.into_owned();
    flat.items.retain(|item| !is_reserve(item));
    Ok(Cow::Owned(flat))
}

/// Does the work of [`elaborate`], but takes a chain that is not closed, and gives each open pin
/// a route with a gap. Every tool that needs a flat design starts here.
pub(crate) fn expand<'a>(
    design: &'a Design,
    device: &Device,
) -> Result<Elaborated<'a>, DesignError> {
    let is_flat = |item: &Item| match item {
        Item::Net(net) if design.version() == Version::V2 && pin_driver(net).is_some() => false,
        item => macro_statement(item).is_none(),
    };
    if design.items.iter().all(is_flat) {
        check_parts(design, device)?;
        return Ok(Elaborated {
            design: Cow::Borrowed(design),
            sources: (design.items.iter())
                .filter_map(|item| match item {
                    Item::Net(net) => Some(net),
                    _ => None,
                })
                .collect(),
            unplaced: Vec::new(),
            open: Vec::new(),
            ports: Vec::new(),
            gaps: Vec::new(),
            open_pins: HashSet::new(),
            pairs: Vec::new(),
        });
    }
    write_out(design, device)
}

/// What the `inpin` of a net without a path becomes, unless it is on the node of the driver.
#[derive(Clone, Copy, PartialEq, Eq)]
enum OpenPins {
    AsWritten,
    /// `route DRIVER ~> PIN`.
    Gaps,
}

/// The driver of a net that has pins to reach, but no `pip` and no `route`. `None` if the
/// text does not give the net one driver.
pub(crate) fn pin_driver(net: &Net) -> Option<RouteStart> {
    let mut driver = net.constant.map(RouteStart::Constant);
    let mut has_sink = false;
    for statement in &net.statements {
        match &statement.kind {
            None => {}
            Some(NetStatementKind::Pip(_) | NetStatementKind::Route(_)) => return None,
            Some(NetStatementKind::Inpin(_)) => has_sink = true,
            Some(NetStatementKind::Outpin(pin)) => {
                let named = RouteStart::Pin(pin.clone());
                if driver
                    .replace(named.clone())
                    .is_some_and(|other| other != named)
                {
                    return None;
                }
            }
        }
    }
    driver.filter(|_| has_sink)
}

/// `driver ~> sink`.
pub(crate) fn gap_to(driver: RouteStart, sink: Pin) -> Route {
    Route {
        start: driver,
        hops: vec![Hop {
            link: Link::Gap,
            step: Step::Pin(sink),
        }],
    }
}

/// [`expand`] for a design that needs its gaps listed, which may have no macros.
pub(crate) fn write_out<'a>(
    design: &'a Design,
    device: &Device,
) -> Result<Elaborated<'a>, DesignError> {
    write_out_with(design, device, OpenPins::Gaps)
}

fn write_out_with<'a>(
    design: &'a Design,
    device: &Device,
    open_pins: OpenPins,
) -> Result<Elaborated<'a>, DesignError> {
    check_parts(design, device)?;
    let (macros, found) = read_macros(design)?;
    let mut elaborator = Elaborator::new(design, device, &macros, found, open_pins);
    let flat = elaborator.design(&macros.top, None);
    let ports = std::mem::take(&mut elaborator.ports);
    let gaps = std::mem::take(&mut elaborator.gaps);
    let sources = std::mem::take(&mut elaborator.sources);
    let unplaced = (macros.unplaced.iter())
        .map(|parts| elaborator.design(parts, Some(Relocation::NONE)))
        .collect();
    let open = settled_but_open(elaborator.found)?;
    Ok(Elaborated {
        pairs: elaborator.pairs,
        sources,
        gaps,
        open_pins: elaborator.open_pins,
        ports,
        unplaced,
        open,
        design: Cow::Owned(flat),
    })
}

/// The macros of `design`, and the faults that leave enough of them to look for more.
fn read_macros(design: &Design) -> Result<(Macros<'_>, Vec<Diagnostic>), DesignError> {
    let mut faults = Faults::new(Sources::of(design));
    if design.version() == Version::V1 {
        for (statement, span) in design.items.iter().filter_map(macro_statement) {
            faults.report(Fault::NeedsVersion2 { statement }, span);
        }
        settled(std::mem::take(&mut faults.found))?;
    }
    match Macros::read(design, &mut faults) {
        Some(macros) => Ok((macros, faults.found)),
        None => Err(sorted(faults.found)),
    }
}

/// Something that the text of a macro names, at the place where elaboration put it. A macro
/// can only move to where it finds the same.
#[derive(Debug, Clone)]
pub(crate) enum Need {
    Site(SiteId),
    Wire(WireId),
    /// The pin of a port.
    Pin {
        site: SiteId,
        name: String,
    },
}

/// A macro that is written out alone. Its parts have its name before theirs.
pub(crate) struct Alone<'a> {
    pub(crate) source: &'a Macro,
    pub(crate) parts: Elaborated<'a>,
    /// The site that the text gives the anchor.
    pub(crate) anchor: SiteId,
    pub(crate) needs: Vec<Need>,
    /// In the order of the text.
    pub(crate) ports: Vec<PortWire>,
}

/// The macros of a design, to write out alone.
pub(crate) struct Library<'a> {
    design: &'a Design,
    device: &'a Device,
    macros: Macros<'a>,
    /// The faults of the names that the design states.
    found: Vec<Diagnostic>,
}

impl<'a> Library<'a> {
    pub(crate) fn read(design: &'a Design, device: &'a Device) -> Result<Self, DesignError> {
        check_parts(design, device)?;
        let (macros, found) = read_macros(design)?;
        Ok(Self {
            design,
            device,
            macros,
            found,
        })
    }

    pub(crate) fn get(&self, name: &str) -> Result<&'a Macro, DesignError> {
        let source = self.macros.get(name);
        Ok(source.ok_or_else(|| self.macros.unknown(name))?)
    }

    fn elaborator(&self) -> Elaborator<'a, '_> {
        let found = self.found.clone();
        Elaborator::new(
            self.design,
            self.device,
            &self.macros,
            found,
            OpenPins::Gaps,
        )
    }

    /// `source` at `site`, or where its text puts it.
    pub(crate) fn write(
        &self,
        source: &'a Macro,
        site: Option<SiteId>,
    ) -> Result<Alone<'a>, DesignError> {
        let mut elaborator = self.elaborator();
        let alone = elaborator.alone(source, site);
        let open = settled_but_open(elaborator.found)?;
        let alone = alone.expect("a macro without a fault is written out");
        let parts = Elaborated {
            open,
            pairs: elaborator.pairs,
            ..alone.parts
        };
        Ok(Alone { parts, ..alone })
    }

    /// The macros with a gap in their nets or in those of a copy that they place, in the order
    /// of the text.
    pub(crate) fn with_gaps(&self) -> impl Iterator<Item = &'a Macro> {
        (self.macros.sources.iter().copied()).filter(|source| self.has_gap(source))
    }

    fn has_gap(&self, source: &Macro) -> bool {
        source.items.iter().any(|item| match item {
            MacroItem::Net(net) => net.statements.iter().any(is_open),
            MacroItem::Place(place) => {
                (self.macros.get(&place.macro_name)).is_some_and(|source| self.has_gap(source))
            }
            MacroItem::Instance(_) | MacroItem::Chain(_) | MacroItem::Comment(_) => false,
        })
    }

    /// Every macro where its text puts it.
    pub(crate) fn write_all(&self) -> Result<Vec<Alone<'a>>, DesignError> {
        let mut elaborator = self.elaborator();
        let alone = (self.macros.sources.iter())
            .filter_map(|source| elaborator.alone(source, None))
            .collect();
        settled(elaborator.found)?;
        Ok(alone)
    }
}

/// Whether `statement` is a route with a gap.
pub(crate) fn is_open(statement: &NetStatement) -> bool {
    statement.kind.as_ref().is_some_and(is_gap)
}

fn is_gap(kind: &NetStatementKind) -> bool {
    matches!(kind, NetStatementKind::Route(route)
        if route.hops.iter().any(|hop| hop.link == Link::Gap))
}

/// Fails if the device does not serve the part of the design or of a file that it includes.
fn check_parts(design: &Design, device: &Device) -> Result<(), DesignError> {
    let sources = Sources::of(design);
    let main = design.header.iter().map(|header| (header, None));
    let mut known = HashSet::new();
    let included = (design.all_items()).filter_map(|item| match item {
        Item::Include(include) => include.included.as_deref(),
        _ => None,
    });
    let included = included
        .filter(|included| known.insert(included.file))
        .map(|included| (&included.header, sources.file(included.file)));
    let wrong = (main.chain(included)).filter(|(header, _)| !device.parts().contains(&header.part));
    let faults = wrong.map(|(header, file)| {
        let whole_file = file.map(|file| Location {
            file: Some(file),
            line: None,
            bytes: None,
            via: Vec::new(),
        });
        Diagnostic {
            fault: Fault::WrongPart {
                design: header.part.clone(),
                parts: device.parts().to_vec(),
            },
            location: (header.span.as_ref())
                .map(|span| sources.locate(span))
                .or(whole_file),
        }
    });
    settled(faults.collect())
}

const BUILT_IN_CODE: Span = Span {
    line: 0,
    bytes: None,
    file: FileId::MAIN,
    via: None,
};

/// Where the names and the places of a design or a macro go.
struct Scope {
    /// The full name of the copy. It is empty outside a copy.
    path: String,
    copy: Option<CopyId>,
    /// `None` outside a macro, where every place stays as it is written.
    relocation: Option<Relocation>,
    is_fixed: bool,
}

impl Scope {
    fn name(&self, name: &str) -> String {
        match self.path.as_str() {
            "" => name.to_owned(),
            path => format!("{path}/{name}"),
        }
    }

    fn pin(&self, pin: &Pin) -> Pin {
        Pin {
            instance: self.name(&pin.instance),
            name: pin.name.clone(),
        }
    }

    /// The place of a statement at `span`. In a copy it is always known.
    fn span(&self, span: &Option<Span>) -> Option<Span> {
        let built = self.copy.map(|_| BUILT_IN_CODE);
        span.clone().or(built).map(|span| Span {
            via: self.copy,
            ..span
        })
    }
}

/// The place of a net in [`Elaborator::nets`].
type NetPlace = usize;

/// A port of a copy, at its new place.
struct BoundPort {
    net: NetPlace,
    wire: WireId,
    pin: Option<(Pin, PinDirection)>,
}

/// The ports of a copy by their names. One that is already a fault is `None`.
type BoundPorts<'a> = HashMap<&'a str, Option<BoundPort>>;

struct MacroCopy<'a> {
    name: String,
    id: CopyId,
    source: &'a Macro,
    ports: BoundPorts<'a>,
}

/// The copies that a design or a macro places. One that is already a fault is `None`.
#[derive(Default)]
struct Copies<'a> {
    by_name: HashMap<String, Option<MacroCopy<'a>>>,
    places: Vec<&'a Placement>,
}

impl<'a> Copies<'a> {
    /// The names of the copies that the statement with the name `array` makes.
    fn array(&self, array: &str) -> Result<Vec<String>, Stop> {
        let place = self.places.iter().find(|place| place.name == array);
        Ok(copy_names(place.ok_or_else(|| self.unknown(array))?))
    }

    fn unknown(&self, name: &str) -> Fault {
        let known = self.places.iter().map(|place| match place.sites.len() {
            1 => place.name.clone(),
            count => format!("{0}[0] to {0}[{1}]", place.name, count - 1),
        });
        Fault::UnknownCopy {
            name: name.to_owned(),
            known: known.collect(),
        }
    }

    fn port(&self, copy: &str, port: &str) -> Result<(&MacroCopy<'a>, &BoundPort), Stop> {
        let copy = self.by_name.get(copy).ok_or_else(|| self.unknown(copy))?;
        let copy = copy.as_ref().ok_or(Stop::Reported)?;
        let bound = copy.ports.get(port).ok_or_else(|| Fault::UnknownPort {
            copy: copy.name.clone(),
            name: port.to_owned(),
            known: (ports_of(copy.source))
                .map(|(_, port)| port.name.clone())
                .collect(),
        })?;
        Ok((copy, bound.as_ref().ok_or(Stop::Reported)?))
    }
}

/// Why a statement is left out.
enum Stop {
    Fault(Box<Fault>),
    /// It needs a part that is already a fault.
    Reported,
}

impl<T: Into<Fault>> From<T> for Stop {
    fn from(fault: T) -> Self {
        Self::Fault(Box::new(fault.into()))
    }
}

/// A net that may be part of another one.
struct JoinedNet<'a> {
    source: &'a Net,
    net: Net,
    /// The nets that are part of this one.
    members: Vec<NetPlace>,
    owner: Option<NetPlace>,
    has_driver: bool,
    /// Whether a chain that is a fault should join this net to another one.
    is_open: bool,
    /// The pin of the port of this net if that drives it.
    port_driver: Option<Pin>,
}

enum Slot {
    Item(Item),
    Net(NetPlace),
}

struct Body<'a> {
    slots: Vec<Slot>,
    ports: BoundPorts<'a>,
}

/// A port of a copy that a net or a chain names.
struct PortUse {
    copy: String,
    port: String,
    net: NetPlace,
}

/// A port that a chain joins.
struct ChainEnd<'c> {
    copy: &'c str,
    port: &'c str,
    bound: &'c BoundPort,
}

impl ChainEnd<'_> {
    fn name(&self) -> PortRef {
        PortRef {
            placement: CopyRef::One(self.copy.to_owned()),
            port: self.port.to_owned(),
        }
    }
}

/// Two ports of a chain that nothing joins, and their nets.
struct OpenEnds<'a> {
    chain: &'a Chain,
    ports: [PortRef; 2],
    nets: [NetPlace; 2],
}

/// A step of a route at its new place.
enum RouteEnd {
    Wire(WireName),
    /// A pin, or a path through a site.
    Site(Step),
}

/// A route as far as it is written out.
#[derive(Clone)]
struct Path {
    route: Route,
    /// The last wire of the route, and the number of hops up to it.
    last_wire: Option<(WireName, usize)>,
}

impl Path {
    fn new(start: RouteStart) -> Self {
        let last_wire = match &start {
            RouteStart::Wire(wire) => Some((wire.clone(), 0)),
            RouteStart::Pin(_) | RouteStart::Constant(_) | RouteStart::Port(_) => None,
        };
        let hops = Vec::new();
        Self {
            route: Route { start, hops },
            last_wire,
        }
    }

    /// The tile that a wire without a tile would be in.
    fn tile(&self) -> Option<&String> {
        self.last_wire.as_ref().map(|(wire, _)| &wire.tile)
    }

    fn push(&mut self, link: Link, end: RouteEnd) {
        let step = match end {
            RouteEnd::Site(step) => step,
            RouteEnd::Wire(name) => {
                let is_implied = self.tile() == Some(&name.tile);
                let step = Step::Wire {
                    tile: (!is_implied).then(|| name.tile.clone()),
                    wire: name.wire.clone(),
                };
                self.last_wire = Some((name, self.route.hops.len() + 1));
                step
            }
        };
        self.route.hops.push(Hop { link, step });
    }

    /// One route to each of `ends`. The first has the whole path. The others start at its last
    /// wire, or where it starts if it has none.
    fn fan_out(self, link: Link, ends: Vec<RouteEnd>) -> Vec<Route> {
        let branch = match &self.last_wire {
            Some((wire, hops)) => {
                let mut branch = Self::new(RouteStart::Wire(wire.clone()));
                branch.route.hops = self.route.hops[*hops..].to_vec();
                branch
            }
            None => self.clone(),
        };
        let paths = iter::once(self).chain(iter::repeat(branch));
        (iter::zip(ends, paths))
            .map(|(end, mut path)| {
                path.push(link, end);
                path.route
            })
            .collect()
    }
}

/// Whether `statement` says that `pin` drives its net.
fn names_driver(statement: &NetStatement, pin: &Pin) -> bool {
    match &statement.kind {
        Some(NetStatementKind::Outpin(outpin)) => outpin == pin,
        Some(NetStatementKind::Route(route)) => route.start == RouteStart::Pin(pin.clone()),
        _ => false,
    }
}

fn states_driver(kind: &NetStatementKind) -> bool {
    match kind {
        NetStatementKind::Outpin(_) => true,
        NetStatementKind::Route(route) => {
            matches!(route.start, RouteStart::Pin(_) | RouteStart::Constant(_))
        }
        NetStatementKind::Inpin(_) | NetStatementKind::Pip(_) => false,
    }
}

struct Elaborator<'a, 'm> {
    device: &'m Device,
    source: &'a Design,
    macros: &'m Macros<'a>,
    copies: Vec<PlacedCopy>,
    found: Vec<Diagnostic>,
    nets: Vec<JoinedNet<'a>>,
    /// The first source of each net that is written.
    sources: Vec<&'a Net>,
    /// The routes with a gap. The `net` of each is a place in `nets` until they are written.
    gaps: Vec<GapRoute<'a>>,
    open_pins: HashSet<ByAddress<'a, NetStatement>>,
    open_pins_become: OpenPins,
    pairs: Vec<OpenPair<'a>>,
    open_ends: Vec<OpenEnds<'a>>,
    /// The sites of the instances. One that is already a fault is `None`.
    sites: HashMap<String, Option<SiteId>>,
    needs: Vec<Need>,
    /// The wires of the ports of all copies.
    ports: Vec<WireId>,
}

impl<'a, 'm> Elaborator<'a, 'm> {
    fn new(
        source: &'a Design,
        device: &'m Device,
        macros: &'m Macros<'a>,
        found: Vec<Diagnostic>,
        open_pins_become: OpenPins,
    ) -> Self {
        Self {
            device,
            source,
            macros,
            copies: Vec::new(),
            found,
            nets: Vec::new(),
            sources: Vec::new(),
            gaps: Vec::new(),
            open_pins: HashSet::new(),
            open_pins_become,
            pairs: Vec::new(),
            open_ends: Vec::new(),
            sites: HashMap::new(),
            needs: Vec::new(),
            ports: Vec::new(),
        }
    }

    fn report(&mut self, fault: impl Into<Fault>, span: Option<&Span>) {
        let sources = Sources {
            files: &self.source.files,
            copies: &self.copies,
        };
        let location = span.map(|span| sources.locate(span));
        self.found.push(Diagnostic {
            fault: fault.into(),
            location,
        });
    }

    fn reporting<T>(
        &mut self,
        span: Option<&Span>,
        result: Result<T, impl Into<Stop>>,
    ) -> Option<T> {
        match result.map_err(Into::into) {
            Ok(value) => return Some(value),
            Err(Stop::Fault(fault)) => self.report(fault, span),
            Err(Stop::Reported) => {}
        }
        None
    }

    /// A design with the `parts` of a design or, with a `relocation`, of a macro that is no
    /// copy.
    fn design(&mut self, parts: &[Part<'a>], relocation: Option<Relocation>) -> Design {
        let scope = Scope {
            path: String::new(),
            copy: None,
            relocation,
            is_fixed: false,
        };
        self.start();
        let slots = self.body(parts, &scope).slots;
        self.written(slots)
    }

    /// `source` alone at `site`, or where its text puts it.
    fn alone(&mut self, source: &'a Macro, site: Option<SiteId>) -> Option<Alone<'a>> {
        let anchor = anchor_of(source)?;
        let anchor = self.reporting(anchor.span.as_ref(), self.device.site(&anchor.site))?;
        let relocation = Relocation::between(anchor, site.unwrap_or(anchor), self.device)
            .map_err(|misfit| self.moved_site(misfit, anchor, &source.name));
        let scope = Scope {
            relocation: Some(self.reporting(source.span.as_ref(), relocation)?),
            path: source.name.clone(),
            copy: None,
            is_fixed: false,
        };
        self.start();
        let Body { slots, ports } = self.body(&parts_of_macro(source), &scope);
        let ports = ports_of(source).filter_map(|(_, port)| {
            let bound = ports.get(port.name.as_str())?.as_ref()?;
            let has_driver = self.nets[self.owner(bound.net)].has_driver;
            Some(PortWire {
                name: port.name.clone(),
                wire: bound.wire,
                direction: match has_driver {
                    true => PinDirection::Output,
                    false => PinDirection::Input,
                },
            })
        });
        Some(Alone {
            source,
            anchor,
            ports: ports.collect(),
            parts: Elaborated {
                design: Cow::Owned(self.written(slots)),
                sources: std::mem::take(&mut self.sources),
                unplaced: Vec::new(),
                open: Vec::new(),
                ports: Vec::new(),
                gaps: std::mem::take(&mut self.gaps),
                open_pins: HashSet::new(),
                pairs: Vec::new(),
            },
            needs: std::mem::take(&mut self.needs),
        })
    }

    /// Forgets the design or the macro before.
    fn start(&mut self) {
        self.nets.clear();
        self.sources.clear();
        self.gaps.clear();
        self.sites.clear();
        self.needs.clear();
    }

    /// A design with the items of `slots`, which has no macros.
    fn written(&mut self, slots: Vec<Slot>) -> Design {
        let mut order = vec![0; self.nets.len()];
        let mut count = 0;
        let item = |slot| match slot {
            Slot::Item(item) => Some(item),
            Slot::Net(place) => {
                let net = self.joined(place)?;
                self.sources.push(self.nets[place].source);
                order[place] = count;
                count += 1;
                Some(Item::Net(net))
            }
        };
        let items = slots.into_iter().filter_map(item).collect();
        for index in 0..self.gaps.len() {
            self.gaps[index].net = order[self.owner(self.gaps[index].net)];
        }
        Design {
            header: self.source.header.clone(),
            items,
            files: self.source.files.clone(),
            copies: self.copies.clone(),
        }
    }

    /// The net at `place` with the statements of its members, unless it is a member itself.
    fn joined(&mut self, place: NetPlace) -> Option<Net> {
        if self.nets[place].owner.is_some() {
            return None;
        }
        let mut members = vec![place];
        let mut next = 0;
        while let Some(&member) = members.get(next) {
            members.extend(&self.nets[member].members);
            next += 1;
        }
        let mut statements: Vec<_> = (members.iter())
            .flat_map(|&member| std::mem::take(&mut self.nets[member].net.statements))
            .collect();
        for JoinedNet {
            net, port_driver, ..
        } in members.iter().map(|&member| &self.nets[member])
        {
            if let Some(pin) = port_driver
                && !(statements.iter()).any(|statement| names_driver(statement, pin))
            {
                let outpin = NetStatement {
                    kind: Some(NetStatementKind::Outpin(pin.clone())),
                    comment: None,
                    span: net.span.clone(),
                };
                statements.insert(0, outpin);
            }
        }
        let JoinedNet {
            net, has_driver, ..
        } = &self.nets[place];
        Some(Net {
            statements,
            port: net.port.clone().filter(|_| !has_driver),
            ..net.clone()
        })
    }

    fn body(&mut self, parts: &[Part<'a>], scope: &Scope) -> Body<'a> {
        let mut copies = Copies::default();
        let mut slots: Vec<Vec<Slot>> = Vec::with_capacity(parts.len());
        for part in parts {
            slots.push(match part {
                Part::Instance(instance) => {
                    let instance = self.instance(instance, scope);
                    instance.into_iter().map(Slot::Item).collect()
                }
                Part::Place(place) => self.place(place, scope, &mut copies),
                Part::Kept(item) => vec![Slot::Item((*item).clone())],
                Part::Net(_) | Part::Chain(_) => Vec::new(),
            });
        }
        let first = self.nets.len();
        let mut ports = BoundPorts::new();
        for (part, slots) in iter::zip(parts, &mut slots) {
            let Part::Net(net) = part else {
                continue;
            };
            let place = self.net(net, scope, &copies, first);
            slots.push(Slot::Net(place));
            if let Some(port) = &net.port {
                let bound = self.bind(port, place, scope);
                let bound = self.reporting(scope.span(&net.span).as_ref(), bound);
                self.ports.extend(bound.as_ref().map(|bound| bound.wire));
                ports.insert(&port.name, bound);
            }
        }
        for part in parts {
            if let Part::Chain(chain) = part {
                self.chain(chain, scope, &copies, first);
            }
        }
        self.group_open_ends(first);
        self.check_inputs(&copies, first);
        Body {
            slots: slots.into_iter().flatten().collect(),
            ports,
        }
    }

    fn instance(&mut self, instance: &Instance, scope: &Scope) -> Option<Item> {
        if scope.relocation.is_none() {
            let site = self.device.site(&instance.site).ok();
            self.sites.insert(instance.name.clone(), site);
            return Some(Item::Instance(instance.clone()));
        }
        let span = scope.span(&instance.span);
        let name = scope.name(&instance.name);
        let site = self.site(&instance.site, scope);
        let site = self.reporting(span.as_ref(), site);
        if let Some(site) = site {
            let has_type = check_site_type(instance, site, self.device);
            self.reporting(span.as_ref(), has_type);
        }
        self.sites.insert(name.clone(), site);
        let mut statements = instance.statements.clone();
        for statement in &mut statements {
            let span = match statement {
                InstanceStatement::Line(line) => &mut line.span,
                InstanceStatement::Setting(setting) => &mut setting.span,
                InstanceStatement::Lut(lut) => &mut lut.span,
            };
            *span = scope.span(span);
        }
        Some(Item::Instance(Instance {
            name,
            site_type: instance.site_type.clone(),
            site: self.device.site_name(site?).to_owned(),
            comment: instance.comment.clone(),
            statements,
            closing_comment: instance.closing_comment.clone(),
            span,
        }))
    }

    fn place(&mut self, place: &'a Placement, scope: &Scope, copies: &mut Copies<'a>) -> Vec<Slot> {
        if !place.sites.is_empty() {
            copies.places.push(place);
        }
        let mut slots = Vec::new();
        for (name, site) in iter::zip(copy_names(place), &place.sites) {
            let copy = self.copy(place, scope.name(&name), site, scope);
            let copy = copy.map(|(copy, parts)| {
                slots.extend(parts);
                copy
            });
            copies.by_name.insert(name, copy);
        }
        slots
    }

    /// The copy of a macro at `site`, and its parts.
    fn copy(
        &mut self,
        place: &'a Placement,
        name: String,
        site: &str,
        outer: &Scope,
    ) -> Option<(MacroCopy<'a>, Vec<Slot>)> {
        let source = self.macros.get(&place.macro_name)?;
        let anchor = anchor_of(source)?;
        let span = outer.span(&place.span);
        let id = CopyId::new(self.copies.len());
        self.copies.push(PlacedCopy {
            name: name.clone(),
            span: span.clone(),
        });
        let anchor_span = anchor.span.clone().map(|span| Span {
            via: Some(id),
            ..span
        });
        let anchor = self.reporting(anchor_span.as_ref(), self.device.site(&anchor.site));
        let site = self.site(site, outer);
        let site = self.reporting(span.as_ref(), site);
        let (anchor, site) = (anchor?, site?);
        let relocation = Relocation::between(anchor, site, self.device)
            .map_err(|misfit| self.moved_site(misfit, anchor, &name));
        let scope = Scope {
            relocation: Some(self.reporting(span.as_ref(), relocation)?),
            path: name.clone(),
            copy: Some(id),
            is_fixed: outer.is_fixed || place.fixed,
        };
        let Body { slots, ports } = self.body(&parts_of_macro(source), &scope);
        let copy = MacroCopy {
            name,
            id,
            source,
            ports,
        };
        Some((copy, slots))
    }

    /// The site that a macro or the design calls `name`.
    fn site(&mut self, name: &str, scope: &Scope) -> Result<SiteId, Stop> {
        let site = self.device.site(name)?;
        let Some(relocation) = scope.relocation else {
            return Ok(site);
        };
        let moved = (relocation.site(site, self.device))
            .map_err(|misfit| self.moved_site(misfit, site, &scope.path))?;
        self.needs.push(Need::Site(moved));
        Ok(moved)
    }

    fn moved_site(&self, misfit: SiteMisfit, site: SiteId, copy: &str) -> Fault {
        let device = self.device;
        let name = |site| device.site_name(site).to_owned();
        let type_name = |site| device.site_type(site).to_owned();
        let copy = copy.to_owned();
        match misfit {
            SiteMisfit::Outside(place) => self.outside(place, format!("site {}", name(site)), copy),
            SiteMisfit::Missing { tile } => Fault::MovedSiteMissing {
                copy,
                site: name(site),
                tile: device.tile_name(tile).to_owned(),
            },
            SiteMisfit::OtherType { moved } => Fault::MovedSiteType {
                copy,
                site: name(site),
                expected: type_name(site),
                moved: name(moved),
                actual: type_name(moved),
            },
            SiteMisfit::NotTheAnchor {
                site: chosen,
                same_place,
            } => Fault::AnchorSite {
                copy,
                anchor: name(site),
                site: name(chosen),
                same_place: same_place.map(name),
            },
        }
    }

    fn outside(&self, place: OutsideGrid, written: String, copy: String) -> Fault {
        let (columns, rows) = self.device.grid_size();
        Fault::OutsideGrid {
            copy,
            written,
            column: place.column,
            row: place.row,
            columns,
            rows,
        }
    }

    /// The wire that a macro calls `name` in `tile`.
    fn wire(
        &mut self,
        tile: &str,
        name: &str,
        relocation: Relocation,
        scope: &Scope,
    ) -> Result<WireId, Stop> {
        let device = self.device;
        let wire = device.wire(device.tile(tile)?, name)?;
        let copy = scope.path.clone();
        let moved = relocation
            .wire(wire, device)
            .map_err(|misfit| match misfit {
                WireMisfit::Outside(place) => self.outside(place, format!("tile {tile}"), copy),
                WireMisfit::Missing { tile } => Fault::MovedWireMissing {
                    copy,
                    wire: device.wire_name(wire),
                    tile: device.tile_name(tile).to_owned(),
                },
            })?;
        self.needs.push(Need::Wire(moved));
        Ok(moved)
    }

    fn wire_name(&mut self, tile: &str, name: &str, scope: &Scope) -> Result<WireName, Stop> {
        let Some(relocation) = scope.relocation else {
            return Ok(WireName {
                tile: tile.to_owned(),
                wire: name.to_owned(),
            });
        };
        let wire = self.wire(tile, name, relocation, scope)?;
        Ok(self.device.wire_name(wire))
    }

    /// Adds `net` to [`Elaborator::nets`] with the nets of the ports that it names. The nets
    /// from `first` on are of the same design or macro.
    fn net(
        &mut self,
        net: &'a Net,
        scope: &Scope,
        copies: &Copies<'a>,
        first: NetPlace,
    ) -> NetPlace {
        let place = self.nets.len();
        let mut statements = Vec::with_capacity(net.statements.len());
        let mut uses = Vec::new();
        let has_open_pins =
            self.source.version() == Version::V2 && self.open_pins_become == OpenPins::Gaps;
        let driver = has_open_pins.then(|| pin_driver(net)).flatten();
        for statement in &net.statements {
            let span = scope.span(&statement.span);
            let mut comment = statement.comment.clone();
            let Some(kind) = &statement.kind else {
                statements.push(NetStatement {
                    kind: None,
                    comment,
                    span,
                });
                continue;
            };
            let gap = (driver.as_ref()).and_then(|driver| self.open_pin(driver, kind, scope));
            if gap.is_some() {
                self.open_pins.insert(ByAddress(statement));
            }
            let kind = gap.as_ref().unwrap_or(kind);
            let mut used = Vec::new();
            let kinds = self.net_statement(kind, scope, copies, &mut used);
            let kinds = self.reporting(span.as_ref(), kinds).unwrap_or_default();
            uses.extend(used.into_iter().map(|used| (used, span.clone())));
            if is_gap(kind)
                && let Some(NetStatementKind::Route(route)) = kinds.first()
            {
                self.gaps.push(GapRoute {
                    source: statement,
                    route: route.clone(),
                    relocation: scope.relocation.unwrap_or(Relocation::NONE),
                    net: place,
                    copy: scope.copy.map(|_| scope.path.clone()),
                    span: span.clone(),
                });
            }
            statements.extend(kinds.into_iter().map(|kind| NetStatement {
                kind: Some(kind),
                comment: comment.take(),
                span: span.clone(),
            }));
        }
        let kinds = statements
            .iter()
            .filter_map(|statement| statement.kind.as_ref());
        self.nets.push(JoinedNet {
            source: net,
            is_open: false,
            has_driver: net.constant.is_some() || { kinds }.any(states_driver),
            net: Net {
                name: scope.name(&net.name),
                constant: net.constant,
                port: net.port.clone(),
                fixed: net.fixed || scope.is_fixed,
                comment: net.comment.clone(),
                statements,
                closing_comment: net.closing_comment.clone(),
                span: scope.span(&net.span),
            },
            members: Vec::new(),
            owner: None,
            port_driver: None,
        });
        for (used, span) in uses {
            let other = self.owner(used.net);
            if other >= first && other != place {
                self.report_two_nets(used, [place, other], span.as_ref());
            } else if other != place {
                self.join(place, other, span.as_ref());
            }
        }
        place
    }

    /// The route with a gap that stands for `kind`, if that is a pin on another node than
    /// `driver`. A pin whose instance or name is a fault stays.
    fn open_pin(
        &self,
        driver: &RouteStart,
        kind: &NetStatementKind,
        scope: &Scope,
    ) -> Option<NetStatementKind> {
        let NetStatementKind::Inpin(sink) = kind else {
            return None;
        };
        let node = |pin: &Pin| {
            let site = self.sites.get(&scope.name(&pin.instance)).copied()??;
            let wire = self.device.pin(site, &pin.name).ok()?;
            Some(self.device.node(wire))
        };
        let end = node(sink)?;
        if let RouteStart::Pin(pin) = driver
            && node(pin)? == end
        {
            return None;
        }
        Some(NetStatementKind::Route(gap_to(
            driver.clone(),
            sink.clone(),
        )))
    }

    fn report_two_nets(&mut self, used: PortUse, nets: [NetPlace; 2], span: Option<&Span>) {
        let [net, other] = nets.map(|net| self.nets[net].net.name.clone());
        let fault = Fault::PortInTwoNets {
            copy: used.copy,
            port: used.port,
            net,
            other,
        };
        self.report(fault, span);
    }

    /// The net that `net` is part of, or `net` itself.
    fn owner(&self, mut net: NetPlace) -> NetPlace {
        while let Some(owner) = self.nets[net].owner {
            net = owner;
        }
        net
    }

    fn join(&mut self, owner: NetPlace, member: NetPlace, span: Option<&Span>) {
        let constant = self.nets[member].net.constant;
        let JoinedNet {
            has_driver,
            is_open,
            ..
        } = self.nets[member];
        self.nets[member].owner = Some(owner);
        let joined = &mut self.nets[owner];
        joined.members.push(member);
        joined.has_driver |= has_driver;
        joined.is_open |= is_open;
        match (joined.net.constant, constant) {
            (Some(one), Some(other)) if one != other => {
                let net = joined.net.name.clone();
                self.report(Fault::NotOneDriver { net, drivers: 2 }, span);
            }
            (one, other) => joined.net.constant = one.or(other),
        }
    }

    /// `kind` with its new names. A route to every copy of an array becomes one route for each.
    fn net_statement(
        &mut self,
        kind: &NetStatementKind,
        scope: &Scope,
        copies: &Copies<'a>,
        uses: &mut Vec<PortUse>,
    ) -> Result<Vec<NetStatementKind>, Stop> {
        Ok(vec![match kind {
            NetStatementKind::Outpin(pin) => NetStatementKind::Outpin(scope.pin(pin)),
            NetStatementKind::Inpin(pin) => NetStatementKind::Inpin(scope.pin(pin)),
            NetStatementKind::Pip(pip) => {
                let source = self.wire_name(&pip.tile, &pip.source, scope)?;
                let destination = self.wire_name(&pip.tile, &pip.destination, scope)?;
                NetStatementKind::Pip(PipName {
                    tile: source.tile,
                    source: source.wire,
                    destination: destination.wire,
                })
            }
            NetStatementKind::Route(route) => {
                let routes = self.route(route, scope, copies, uses)?;
                return Ok(routes.into_iter().map(NetStatementKind::Route).collect());
            }
        }])
    }

    fn route(
        &mut self,
        route: &Route,
        scope: &Scope,
        copies: &Copies<'a>,
        uses: &mut Vec<PortUse>,
    ) -> Result<Vec<Route>, Stop> {
        let mut use_port = |copy: &str, port: &str| {
            let (copy, bound) = copies.port(copy, port)?;
            uses.push(PortUse {
                copy: copy.name.clone(),
                port: port.to_owned(),
                net: bound.net,
            });
            Ok::<_, Stop>(bound)
        };
        let mut written_tile = None;
        let start = match &route.start {
            RouteStart::Pin(pin) => RouteStart::Pin(scope.pin(pin)),
            RouteStart::Constant(constant) => RouteStart::Constant(*constant),
            RouteStart::Wire(name) => {
                written_tile = Some(name.tile.as_str());
                RouteStart::Wire(self.wire_name(&name.tile, &name.wire, scope)?)
            }
            RouteStart::Port(name) => match &name.placement {
                CopyRef::One(copy) => self.start_at(use_port(copy, &name.port)?),
                CopyRef::All(_) => return Err(Fault::PortsInsideRoute(name.clone()).into()),
            },
        };
        let mut path = Path::new(start);
        for (index, Hop { link, step }) in route.hops.iter().enumerate() {
            let step = match step {
                Step::Pin(pin) => RouteEnd::Site(Step::Pin(scope.pin(pin))),
                Step::Through { site, entry, exit } => RouteEnd::Site(Step::Through {
                    site: match scope.relocation {
                        Some(_) => self.device.site_name(self.site(site, scope)?).to_owned(),
                        None => site.clone(),
                    },
                    entry: entry.clone(),
                    exit: exit.clone(),
                }),
                Step::Wire { tile, wire } => {
                    written_tile = tile.as_deref().or(written_tile);
                    let Some(tile_name) = written_tile else {
                        return Err(Fault::StepWithoutTile { wire: wire.clone() }.into());
                    };
                    RouteEnd::Wire(self.wire_name(tile_name, wire, scope)?)
                }
                Step::Port(name) => match &name.placement {
                    CopyRef::One(copy) => self.step_to(use_port(copy, &name.port)?),
                    CopyRef::All(array) if index + 1 == route.hops.len() => {
                        let ends = (copies.array(array)?.iter())
                            .map(|copy| Ok(self.step_to(use_port(copy, &name.port)?)))
                            .collect::<Result<Vec<_>, Stop>>()?;
                        return Ok(path.fan_out(*link, ends));
                    }
                    CopyRef::All(_) => return Err(Fault::PortsInsideRoute(name.clone()).into()),
                },
            };
            path.push(*link, step);
        }
        Ok(vec![path.route])
    }

    /// A route from `port`. An input pin does not drive its net, so its wire starts the route.
    fn start_at(&self, port: &BoundPort) -> RouteStart {
        match &port.pin {
            Some((pin, PinDirection::Output)) => RouteStart::Pin(pin.clone()),
            _ => RouteStart::Wire(self.device.wire_name(port.wire)),
        }
    }

    fn step_to(&self, port: &BoundPort) -> RouteEnd {
        match &port.pin {
            Some((pin, _)) => RouteEnd::Site(Step::Pin(pin.clone())),
            None => RouteEnd::Wire(self.device.wire_name(port.wire)),
        }
    }

    /// Finds the place of `port`, which is of the net at `net`. An output pin drives the net,
    /// unless the net names another driver.
    fn bind(&mut self, port: &Port, net: NetPlace, scope: &Scope) -> Result<BoundPort, Stop> {
        let relocation = (scope.relocation).ok_or(Stop::Reported)?;
        let pin = match &port.at {
            PortPlace::Wire(name) => {
                let wire = self.wire(&name.tile, &name.wire, relocation, scope)?;
                self.move_port(net, port, PortPlace::Wire(self.device.wire_name(wire)));
                return Ok(BoundPort {
                    net,
                    wire,
                    pin: None,
                });
            }
            PortPlace::Pin(pin) => scope.pin(pin),
        };
        let site = (self.sites.get(&pin.instance)).ok_or_else(|| Fault::UnknownInstance {
            name: pin.instance.clone(),
        })?;
        let site = site.ok_or(Stop::Reported)?;
        let (wire, direction) = self.device.pin_and_direction(site, &pin.name)?;
        self.needs.push(Need::Pin {
            site,
            name: pin.name.clone(),
        });
        self.move_port(net, port, PortPlace::Pin(pin.clone()));
        let joined = &mut self.nets[net];
        if direction == PinDirection::Output && !joined.has_driver {
            joined.has_driver = true;
            joined.port_driver = Some(pin.clone());
        }
        Ok(BoundPort {
            net,
            wire,
            pin: Some((pin, direction)),
        })
    }

    fn move_port(&mut self, net: NetPlace, port: &Port, at: PortPlace) {
        self.nets[net].net.port = Some(Port {
            name: port.name.clone(),
            at,
        });
    }

    /// Joins the ports of each copy to those of the next one. The nets from `first` on are of
    /// the same design or macro.
    fn chain(&mut self, chain: &'a Chain, scope: &Scope, copies: &Copies<'a>, first: NetPlace) {
        let span = scope.span(&chain.span);
        let span = span.as_ref();
        let Some(names) = self.reporting(span, copies.array(&chain.array)) else {
            return;
        };
        if names.len() < 2 {
            self.report(Fault::ShortChain(scope.name(&chain.array)), span);
        }
        let (from, to) = (chain.from.port_count(), chain.to.port_count());
        if from != to {
            self.report(Fault::UnevenChain { from, to }, span);
            return;
        }
        for (from, to) in iter::zip(chain.from.ports(), chain.to.ports()) {
            for copy in names.windows(2) {
                let ports = [(&copy[0], &from), (&copy[1], &to)].map(|(copy, port)| PortRef {
                    placement: CopyRef::One(copy.clone()),
                    port: port.clone(),
                });
                let ends = [(&copy[0], &from), (&copy[1], &to)].map(|(copy, port)| {
                    let (copy, bound) = copies.port(copy, port)?;
                    let copy = &copy.name;
                    Ok::<_, Stop>(ChainEnd { copy, port, bound })
                });
                let [from, to] = ends.map(|end| self.reporting(span, end));
                let (Some(from), Some(to)) = (from, to) else {
                    break;
                };
                let nets = [&from, &to].map(|end| self.owner(end.bound.net));
                if !self.join_ends([from, to], span, first) {
                    self.open_ends.push(OpenEnds { chain, ports, nets });
                }
            }
        }
    }

    /// Joins two ports, or returns false and reports an open chain if no PIPs join them.
    fn join_ends(&mut self, ends: [ChainEnd<'_>; 2], span: Option<&Span>, first: NetPlace) -> bool {
        let nets @ [left, right] = [&ends[0], &ends[1]].map(|end| self.owner(end.bound.net));
        if left == right {
            return true;
        }
        let [from, to] = ends;
        if left >= first && right >= first {
            let used = PortUse {
                copy: to.copy.to_owned(),
                port: to.port.to_owned(),
                net: right,
            };
            self.report_two_nets(used, nets, span);
            return true;
        }
        let starts_at_to = self.nets[right].has_driver && !self.nets[left].has_driver;
        let (start, end) = if starts_at_to {
            (&to, &from)
        } else {
            (&from, &to)
        };
        let device = self.device;
        let is_reached = |wire| device.node(wire) == device.node(start.bound.wire);
        let Some(pips) = way_in(device, end.bound.wire, is_reached) else {
            let (from, to) = (from.name(), to.name());
            self.report(Fault::OpenChain { from, to }, span);
            self.nets[left].is_open = true;
            self.nets[right].is_open = true;
            return false;
        };
        let track = Track {
            start: Position::Wire(start.bound.wire),
            tie_off: None,
            pips,
            end: match end.bound.pin {
                Some(_) => End::Pin(end.bound.wire),
                None => End::Wire(end.bound.wire),
            },
        };
        let mut path = Path::new(self.start_at(start.bound));
        for hop in hops(device, &[track]) {
            path.push(
                Link::Path,
                match hop {
                    route_reader::Hop::Wire(wire) => RouteEnd::Wire(device.wire_name(wire)),
                    route_reader::Hop::Pin(_) => self.step_to(end.bound),
                    route_reader::Hop::Through(pip) => RouteEnd::Site(through_step(device, pip)),
                },
            );
        }
        let (owner, member) = if right >= first {
            (right, left)
        } else {
            (left, right)
        };
        self.join(owner, member, span);
        self.nets[owner].net.statements.push(NetStatement {
            kind: Some(NetStatementKind::Route(path.route)),
            comment: None,
            span: span.cloned(),
        });
        true
    }

    /// Finds the net for the route of each pair of ports that the chains of a design or a macro
    /// leave open, and which port comes first. The nets from `first` on are of the same design
    /// or macro.
    fn group_open_ends(&mut self, first: NetPlace) {
        let open = std::mem::take(&mut self.open_ends);
        let mut groups: HashMap<NetPlace, NetPlace> = HashMap::new();
        let group = |groups: &HashMap<_, _>, mut net| {
            while let Some(&next) = groups.get(&net) {
                net = next;
            }
            net
        };
        for OpenEnds { nets, .. } in &open {
            let [left, right] = nets.map(|net| group(&groups, net));
            if left != right {
                groups.insert(left.min(right), left.max(right));
            }
        }
        let is_driven = |net: NetPlace| {
            let JoinedNet {
                net: joined,
                has_driver,
                ..
            } = &self.nets[net];
            *has_driver || (net >= first && joined.port.is_some())
        };
        let mut driven: HashMap<NetPlace, bool> = (open.iter().flat_map(|open| open.nets))
            .map(|net| (net, is_driven(net)))
            .collect();
        let mut is_reversed = vec![false; open.len()];
        let mut waiting: Vec<_> = (0..open.len()).collect();
        loop {
            let before = waiting.len();
            waiting.retain(|&index| {
                let [left, right] = open[index].nets;
                let ends = [driven[&left], driven[&right]];
                is_reversed[index] = ends == [false, true];
                driven.extend(
                    ends.contains(&true)
                        .then_some([(left, true), (right, true)])
                        .into_iter()
                        .flatten(),
                );
                !ends.contains(&true)
            });
            if waiting.len() == before {
                break;
            }
        }
        for (OpenEnds { chain, ports, nets }, is_reversed) in iter::zip(open, is_reversed) {
            let owner = group(&groups, nets[0]);
            let joins = match owner >= first {
                true => Joins::Net(ByAddress(self.nets[owner].source)),
                false => Joins::New(owner),
            };
            let [from, to] = ports;
            let ends = if is_reversed { [to, from] } else { [from, to] };
            self.pairs.push(OpenPair { chain, ends, joins });
        }
    }

    /// Reports each input port of a copy that no net joins to a driver, unless a chain that
    /// names it is a fault. A net from `first` on may get its driver from elsewhere.
    fn check_inputs(&mut self, copies: &Copies<'a>, first: NetPlace) {
        let names = copies.places.iter().flat_map(|place| copy_names(place));
        for copy in names.filter_map(|name| copies.by_name.get(&name)?.as_ref()) {
            for (net, port) in ports_of(copy.source) {
                let Some(Some(bound)) = copy.ports.get(port.name.as_str()) else {
                    continue;
                };
                let owner = self.owner(bound.net);
                let joined = &self.nets[owner];
                if owner < first && !joined.has_driver && !joined.is_open {
                    let span = net.span.clone().map(|span| Span {
                        via: Some(copy.id),
                        ..span
                    });
                    let fault = Fault::UnconnectedPort {
                        copy: copy.name.clone(),
                        port: port.name.clone(),
                    };
                    self.report(fault, span.as_ref());
                }
            }
        }
    }
}
