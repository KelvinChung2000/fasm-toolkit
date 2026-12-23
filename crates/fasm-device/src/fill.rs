use crate::compile::{Checked, check};
use crate::elaborate::{
    ByAddress, Elaborated, GapRoute, Library, expand, fan_out, gap_to, is_open, pin_driver,
    write_out,
};
use crate::fault::{Faults, Location, Sources, settled, without_open};
use crate::flat::{exit_name, start_name, step_name};
use crate::layout::written_copies;
use crate::places::{Context, Found, NoPath, Place, fill};
use crate::route_reader::{self, Position};
use crate::route_writer::{End, Track, hops, through_step};
use crate::{DesignError, Device, Diagnostic, Fault};
use fasm::{
    Design, Hop, Imported, Instance, Item, Link, MacroItem, Net, NetStatement, NetStatementKind,
    Route, RouteStart, Step, Version, WireName,
};
use std::collections::{HashMap, HashSet};

/// What [`route`] fills.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RouteOptions {
    /// Patterns for the names of nets, where `*` stands for any text. The gaps of a net that
    /// matches none of them stay open. An empty list is for every net.
    pub nets: Vec<String>,
}

impl RouteOptions {
    fn has(&self, net: &str) -> bool {
        self.nets.is_empty() || self.nets.iter().any(|pattern| matches(pattern, net))
    }
}

/// Whether `pattern` stands for `name`. Its `*` is any text.
fn matches(pattern: &str, name: &str) -> bool {
    let Some((first, rest)) = pattern.split_once('*') else {
        return pattern == name;
    };
    let Some(name) = name.strip_prefix(first) else {
        return false;
    };
    let ends = name.char_indices().map(|(index, _)| index);
    ends.chain([name.len()])
        .any(|end| matches(rest, &name[end..]))
}

/// `design` with a path in the place of each gap. Each path has the fewest PIPs that are free, in
/// the order of the text. No net moves to make room. The rest of the design and the imported files
/// stay as they are.
///
/// The path of a gap in a macro holds in every copy. Fails with each gap that has no path or is
/// in an imported file, and with the faults that [`compile`](crate::compile) finds.
pub fn route(
    design: &Design,
    device: &Device,
    options: &RouteOptions,
) -> Result<Design, DesignError> {
    let elaborated = write_out(design, device)?;
    check_imported(design, &elaborated, device)?;
    let explicit = write_gaps(design, &elaborated.open_pins, options);
    check_patterns(&explicit, options)?;
    let has_gap = nets(&explicit).any(|net| options.has(&net.name) && has_gap(net));
    if !has_gap {
        check_closed(&elaborated, device, design.version())?;
        return Ok(design.clone());
    }
    let filled = fill_gaps(&explicit, device, options)?;
    let result = rewrite(&explicit, |net, _| Net {
        statements: (net.statements.iter())
            .map(|statement| match filled.get(&ByAddress(statement)) {
                Some(route) => with_route(statement, route.clone()),
                None => statement.clone(),
            })
            .collect(),
        ..net.clone()
    });
    check_closed(&expand(&result, device)?, device, result.version())?;
    Ok(result)
}

/// Checks everything but the gaps.
fn check_closed<'a>(
    elaborated: &'a Elaborated<'a>,
    device: &'a Device,
    version: Version,
) -> Result<Checked<'a>, DesignError> {
    check(elaborated, device, version, drop).map_err(without_open)
}

/// Fails with each gap of an imported file.
fn check_imported(
    design: &Design,
    elaborated: &Elaborated<'_>,
    device: &Device,
) -> Result<(), DesignError> {
    let imported = design.items.iter().filter_map(|item| match item {
        Item::Import(import) => import.imported.as_deref(),
        _ => None,
    });
    let may_be_open = |statement: &NetStatement| {
        is_open(statement) || elaborated.open_pins.contains(&ByAddress(statement))
    };
    let mut nets = nets_of(imported.flat_map(Imported::all_items));
    if !nets.any(|net| net.statements.iter().any(may_be_open)) {
        return Ok(());
    }
    let open: HashSet<_> = imported_gaps(elaborated, device, design.version()).collect();
    settled(
        open.into_iter()
            .map(|location| Diagnostic {
                fault: Fault::OpenInImport,
                location: Some(location),
            })
            .collect(),
    )
}

/// The statements of imported files that have a gap to fill.
fn imported_gaps(
    elaborated: &Elaborated<'_>,
    device: &Device,
    version: Version,
) -> impl Iterator<Item = Location> {
    let found = match check(elaborated, device, version, drop) {
        Ok(checked) => checked.open,
        Err(error) => error.diagnostics,
    };
    let gaps = (found.into_iter()).filter(|found| matches!(found.fault, Fault::OpenGap { .. }));
    let places = gaps.filter_map(|gap| gap.location);
    places
        .filter(|place| place.file.is_some())
        .map(|place| Location {
            via: Vec::new(),
            ..place
        })
}

fn with_route(statement: &NetStatement, route: Route) -> NetStatement {
    NetStatement {
        kind: Some(NetStatementKind::Route(route)),
        ..statement.clone()
    }
}

fn has_gap(net: &Net) -> bool {
    net.statements.iter().any(is_open)
}

fn check_patterns(design: &Design, options: &RouteOptions) -> Result<(), DesignError> {
    let is_unknown = |pattern: &&String| !nets(design).any(|net| matches(pattern, &net.name));
    let unknown = options.nets.iter().filter(is_unknown);
    settled(
        unknown
            .map(|pattern| Diagnostic {
                fault: Fault::UnknownNet(pattern.clone()),
                location: None,
            })
            .collect(),
    )
}

/// The nets of `design`, of its macros and of the files that it imports, in the order of the
/// text.
fn nets(design: &Design) -> impl Iterator<Item = &Net> {
    nets_of(design.all_items())
}

fn nets_of<'a>(items: impl Iterator<Item = &'a Item>) -> impl Iterator<Item = &'a Net> {
    items.flat_map(|item| {
        let (net, parts) = match item {
            Item::Net(net) => (Some(net), [].as_slice()),
            Item::Macro(source) => (None, source.items.as_slice()),
            _ => (None, [].as_slice()),
        };
        let parts = parts.iter().filter_map(|part| match part {
            MacroItem::Net(net) => Some(net),
            _ => None,
        });
        net.into_iter().chain(parts)
    })
}

/// `design` with each net as `net` gives it, which also gets the instances beside the net. An
/// imported file stays as it is.
fn rewrite<'a>(design: &'a Design, net: impl Fn(&'a Net, &[&'a Instance]) -> Net) -> Design {
    let instances: Vec<_> = (design.all_items())
        .filter_map(|item| match item {
            Item::Instance(instance) => Some(instance),
            _ => None,
        })
        .collect();
    let items = design.items.iter().map(|item| match item {
        Item::Net(source) => Item::Net(net(source, &instances)),
        Item::Macro(source) => {
            let instances: Vec<_> = (source.items.iter())
                .filter_map(|item| match item {
                    MacroItem::Instance(instance) => Some(instance),
                    _ => None,
                })
                .collect();
            let items = source.items.iter().map(|item| match item {
                MacroItem::Net(source) => MacroItem::Net(net(source, &instances)),
                _ => item.clone(),
            });
            Item::Macro(fasm::Macro {
                items: items.collect(),
                ..source.clone()
            })
        }
        _ => item.clone(),
    });
    Design {
        items: items.collect(),
        ..design.clone()
    }
}

/// `design` with one route for each gap to fill. A gap to several ends becomes one route for
/// each, and each of the `open_pins` gets a route.
fn write_gaps(
    design: &Design,
    open_pins: &HashSet<ByAddress<'_, NetStatement>>,
    options: &RouteOptions,
) -> Design {
    rewrite(design, |net, instances| {
        if !options.has(&net.name) {
            return net.clone();
        }
        let driver = pin_driver(net);
        let with_pin = |statement: &NetStatement| match (&driver, &statement.kind) {
            (Some(driver), Some(NetStatementKind::Inpin(pin)))
                if open_pins.contains(&ByAddress(statement)) =>
            {
                vec![with_route(statement, gap_to(driver.clone(), pin.clone()))]
            }
            _ => gap_routes(statement, instances),
        };
        Net {
            statements: net.statements.iter().flat_map(with_pin).collect(),
            ..net.clone()
        }
    })
}

/// One route to each end if `statement` has a gap before several of them. The comment stays with
/// the first.
fn gap_routes(statement: &NetStatement, instances: &[&Instance]) -> Vec<NetStatement> {
    let Some(NetStatementKind::Route(route)) = &statement.kind else {
        return vec![statement.clone()];
    };
    if route.hops.last().is_none_or(|hop| hop.link == Link::Path) {
        return vec![statement.clone()];
    }
    let copies = |array: &str| {
        let array = instances.iter().find(|instance| instance.name == array);
        Ok::<_, Box<Fault>>(written_copies(array.expect(KNOWN)))
    };
    let routes = fan_out(route, copies).expect(KNOWN);
    (routes.into_iter().enumerate())
        .map(|(index, route)| NetStatement {
            comment: statement.comment.clone().filter(|_| index == 0),
            ..with_route(statement, route)
        })
        .collect()
}

const KNOWN: &str = "the names of a design without faults are known";

/// The routes that take the place of those with a gap.
type Filled<'a> = HashMap<ByAddress<'a, NetStatement>, Route>;

/// A route with a gap at one of its places.
struct RoutePlace<'e> {
    context: usize,
    gap: &'e GapRoute<'e>,
    start: Position,
    hops: Vec<route_reader::Hop>,
}

struct Filler<'a, 'e> {
    device: &'e Device,
    /// The design, then each macro with a gap at the place where it is written.
    contexts: Vec<Context<'e>>,
    faults: Faults<'a>,
    filled: Filled<'a>,
}

/// The PIPs of a gap in the text of a route.
struct Text {
    /// The wire where the route leaves the rest of its net, if that is not where it starts.
    start: Option<WireName>,
    /// The steps before the one that ends the gap. Each wire has its tile.
    steps: Vec<Step>,
}

/// Fills each gap of the nets of `design` that `options` has.
fn fill_gaps<'a>(
    design: &'a Design,
    device: &Device,
    options: &RouteOptions,
) -> Result<Filled<'a>, DesignError> {
    let library = Library::read(design, device)?;
    let mut written = vec![write_out(design, device)?];
    for source in library.with_gaps() {
        written.push(library.write(source, None)?.parts);
    }
    let contexts = written.iter().enumerate().map(|(index, parts)| {
        let version = if index == 0 {
            design.version()
        } else {
            Version::V2
        };
        let checked = check_closed(parts, device, version)?;
        let sources = Sources::of(&parts.design);
        Ok(Context::new(checked, &parts.gaps, sources, device))
    });
    let mut filler = Filler {
        device,
        contexts: contexts.collect::<Result<_, DesignError>>()?,
        faults: Faults::new(Sources::of(design)),
        filled: HashMap::new(),
    };
    let mut places: HashMap<ByAddress<'_, NetStatement>, Vec<RoutePlace<'_>>> = HashMap::new();
    for is_copy in [false, true] {
        for (context, parts) in written.iter().enumerate() {
            for gap in (parts.gaps.iter()).filter(|gap| gap.copy.is_some() == is_copy) {
                let (start, hops) = filler.contexts[context].way_points(gap);
                places
                    .entry(ByAddress(gap.source))
                    .or_default()
                    .push(RoutePlace {
                        context,
                        gap,
                        start,
                        hops,
                    });
            }
        }
    }
    for net in nets(design).filter(|net| options.has(&net.name)) {
        for statement in &net.statements {
            if let Some(NetStatementKind::Route(route)) = &statement.kind
                && let Some(places) = places.get(&ByAddress(statement))
            {
                filler.route(net, statement, route, places);
            }
        }
    }
    settled(filler.faults.found)?;
    Ok(filler.filled)
}

/// A step of a new route. `tile` is the one of a wire.
struct NewStep {
    link: Link,
    step: Step,
    tile: Option<String>,
    is_new: bool,
}

impl<'a> Filler<'a, '_> {
    /// Fills each gap of one route. A fault leaves the others to fill.
    fn route(
        &mut self,
        net: &'a Net,
        statement: &'a NetStatement,
        route: &Route,
        places: &[RoutePlace<'_>],
    ) {
        let mut start = route.start.clone();
        let mut tile = match &route.start {
            RouteStart::Wire(name) => Some(name.tile.as_str()),
            _ => None,
        };
        let mut from = start_name(&start);
        let mut steps = Vec::with_capacity(route.hops.len());
        for (index, Hop { link, step }) in route.hops.iter().enumerate() {
            if let Step::Wire {
                tile: Some(named), ..
            } = step
            {
                tile = Some(named);
            }
            let to = step_name(step, tile);
            let mut link = *link;
            if link == Link::Gap {
                let may_leave = index == 0 && self.names_start(net, statement, &route.start);
                match self.gap(places, index, may_leave) {
                    Ok(text) => {
                        start = text.start.map_or(start, RouteStart::Wire);
                        steps.extend(text.steps.into_iter().map(|step| NewStep {
                            link: Link::Path,
                            tile: match &step {
                                Step::Wire { tile, .. } => tile.clone(),
                                _ => None,
                            },
                            step,
                            is_new: true,
                        }));
                        link = Link::Path;
                    }
                    Err(stop) => self.report(*stop, [from, to], statement, places),
                }
            }
            steps.push(NewStep {
                link,
                step: step.clone(),
                tile: tile.map(str::to_owned),
                is_new: false,
            });
            from = exit_name(step, tile);
        }
        let hops = written_hops(&start, steps);
        (self.filled).insert(ByAddress(statement), Route { start, hops });
    }

    fn report(
        &mut self,
        NoPath { place, obstacle }: NoPath,
        [from, to]: [String; 2],
        statement: &NetStatement,
        places: &[RoutePlace<'_>],
    ) {
        let RoutePlace { context, gap, .. } = &places[place];
        match (&gap.copy, obstacle) {
            (Some(copy), Some(obstacle)) => self.faults.found.push(Diagnostic {
                fault: Fault::NoPathInCopy {
                    from,
                    to,
                    copy: copy.clone(),
                    obstacle,
                },
                location: (gap.span.as_ref())
                    .map(|span| self.contexts[*context].sources.locate(span)),
            }),
            (_, obstacle) => {
                let fault = Fault::NoPath { from, to, obstacle };
                self.faults.report(fault, statement.span.as_ref());
            }
        }
    }

    /// Whether another statement of `net` names what `start` does, so that a route can start
    /// elsewhere.
    fn names_start(&self, net: &'a Net, statement: &NetStatement, start: &RouteStart) -> bool {
        if let RouteStart::Constant(constant) = start
            && net.constant == Some(*constant)
        {
            return true;
        }
        let others = net
            .statements
            .iter()
            .filter(|other| !std::ptr::eq(*other, statement));
        { others }.any(|other| match &other.kind {
            Some(NetStatementKind::Outpin(pin)) => {
                matches!(start, RouteStart::Pin(name) if name == pin)
            }
            Some(NetStatementKind::Route(route)) => {
                let route = self.filled.get(&ByAddress(other)).unwrap_or(route);
                route.start == *start || has_step(route, start)
            }
            _ => false,
        })
    }

    /// Finds a path for the gap before the step at `index`, and writes it.
    fn gap(
        &mut self,
        places: &[RoutePlace<'_>],
        index: usize,
        may_leave: bool,
    ) -> Result<Text, Box<NoPath>> {
        let device = self.device;
        let ends: Vec<_> = (places.iter())
            .map(
                |RoutePlace {
                     context,
                     gap,
                     start,
                     hops,
                 }| Place {
                    context: *context,
                    net: gap.net,
                    relocation: gap.relocation,
                    start: match index.checked_sub(1) {
                        Some(before) => Position::Wire(hops[before].exit(device)),
                        None => *start,
                    },
                    sink: hops[index],
                },
            )
            .collect();
        let Found { known, new } = fill(&mut self.contexts, &ends)?;
        let is_wire = matches!(ends[0].sink, route_reader::Hop::Wire(_));
        let leaves = may_leave && !known.is_empty() && !(new.is_empty() && is_wire);
        let pips = if leaves { new } else { [known, new].concat() };
        let tracks: Vec<_> = (ends.iter())
            .map(|place| {
                let pips: Vec<_> = (pips.iter())
                    .map(|&pip| place.relocation.pip(pip, device).expect(HOLDS))
                    .collect();
                let first = pips.first().map(|&pip| device.endpoints(pip).0);
                let entry = place.sink.entry(device);
                let is_constant = matches!(place.start, Position::Constant(_));
                Track {
                    start: match leaves {
                        true => Position::Wire(first.unwrap_or(entry)),
                        false => place.start,
                    },
                    tie_off: first.filter(|_| is_constant && !leaves),
                    pips,
                    end: if is_wire {
                        End::Wire(entry)
                    } else {
                        End::Pin(entry)
                    },
                }
            })
            .collect();
        let start = match tracks[0].start {
            Position::Wire(wire) if leaves => Some(device.wire_name(wire)),
            _ => None,
        };
        let mut steps = hops(device, &tracks);
        steps.pop();
        let steps = steps.into_iter().map(|hop| match hop {
            route_reader::Hop::Through(pip) => through_step(device, pip),
            hop => {
                let WireName { tile, wire } = device.wire_name(hop.entry(device));
                Step::Wire {
                    tile: Some(tile),
                    wire,
                }
            }
        });
        Ok(Text {
            start,
            steps: steps.collect(),
        })
    }
}

const HOLDS: &str = "a path has its PIPs at every place";

fn has_step(route: &Route, start: &RouteStart) -> bool {
    let mut current = match &route.start {
        RouteStart::Wire(name) => Some(name.tile.as_str()),
        _ => None,
    };
    route.hops.iter().any(|hop| match (&hop.step, start) {
        (Step::Wire { tile, wire }, start) => {
            current = tile.as_deref().or(current);
            matches!(start, RouteStart::Wire(name)
                if name.wire == *wire && Some(name.tile.as_str()) == current)
        }
        (Step::Pin(pin), RouteStart::Pin(name)) => pin == name,
        _ => false,
    })
}

/// The hops of a route from `start`. A wire has its tile if the text of the design writes it,
/// or if it is not the one of the last wire before it.
fn written_hops(start: &RouteStart, steps: Vec<NewStep>) -> Vec<Hop> {
    let mut last = match start {
        RouteStart::Wire(name) => Some(name.tile.clone()),
        _ => None,
    };
    let hops = steps.into_iter().map(
        |NewStep {
             link,
             step,
             tile,
             is_new,
         }| {
            let step = match step {
                Step::Wire {
                    tile: written,
                    wire,
                } => {
                    let is_implied = last == tile;
                    last.clone_from(&tile);
                    let is_written = !is_implied || (written.is_some() && !is_new);
                    let tile = tile.filter(|_| is_written);
                    Step::Wire { tile, wire }
                }
                step => step,
            };
            Hop { link, step }
        },
    );
    hops.collect()
}
