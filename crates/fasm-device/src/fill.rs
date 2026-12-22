use crate::compile::{Checked, check};
use crate::elaborate::{
    ByAddress, Elaborated, GapRoute, Joins, Library, OpenPair, expand, gap_to, is_open, pin_driver,
    write_out,
};
use crate::fault::{Faults, Sources, settled, without_open};
use crate::flat::{exit_name, start_name, step_name};
use crate::macros::copy_names;
use crate::places::{Context, Found, NoPath, Place, fill};
use crate::route_reader::{self, Position};
use crate::route_writer::{End, Track, hops, through_step};
use crate::{DesignError, Device, Diagnostic, Fault};
use fasm::{
    Chain, CopyRef, Design, Hop, Included, Item, Link, MacroItem, Net, NetStatement,
    NetStatementKind, Placement, PortRef, Route, RouteStart, Step, Version, WireName,
};
use std::collections::{HashMap, HashSet};
use std::iter;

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

/// `design` with a path in the place of each gap, and with a net for the ports that a `chain`
/// leaves open. Each path has the fewest PIPs that are free, in the order of the text. No net
/// moves to make room. The rest of the design and the included files stay as they are.
///
/// The path of a gap in a macro holds in every copy. Fails with each gap that has no path or is
/// in an included file, and with the faults that [`compile`](crate::compile) finds.
pub fn route(
    design: &Design,
    device: &Device,
    options: &RouteOptions,
) -> Result<Design, DesignError> {
    let elaborated = write_out(design, device).map_err(without_open)?;
    check_included(design, &elaborated, options)?;
    let explicit = write_gaps(design, &elaborated, options);
    check_patterns(&explicit, options)?;
    let has_gap = nets(&explicit).any(|net| options.has(&net.name) && has_gap(net));
    if !has_gap {
        check_closed(&elaborated, device, design.version())?;
        return Ok(design.clone());
    }
    let filled = fill_gaps(&explicit, device, options)?;
    let result = rewrite(
        &explicit,
        |net, _| Net {
            statements: (net.statements.iter())
                .map(|statement| match filled.get(&ByAddress(statement)) {
                    Some(route) => with_route(statement, route.clone()),
                    None => statement.clone(),
                })
                .collect(),
            ..net.clone()
        },
        |_| Vec::new(),
    );
    check_closed(&expand(&result, device)?, device, result.version())?;
    Ok(result)
}

/// Checks everything but the gaps and the chains that are open.
fn check_closed<'a>(
    elaborated: &'a Elaborated<'a>,
    device: &'a Device,
    version: Version,
) -> Result<Checked<'a>, DesignError> {
    check(elaborated, device, version, drop).map_err(without_open)
}

/// Fails with each gap and each chain of an included file that is open, and with each chain
/// whose route belongs in a net of such a file.
fn check_included(
    design: &Design,
    Elaborated {
        pairs, open_pins, ..
    }: &Elaborated<'_>,
    options: &RouteOptions,
) -> Result<(), DesignError> {
    let included = design.items.iter().filter_map(|item| match item {
        Item::Include(include) => include.included.as_deref(),
        _ => None,
    });
    let items: Vec<_> = included.flat_map(Included::all_items).collect();
    let nets: HashSet<_> = nets_of(items.iter().copied()).map(ByAddress).collect();
    let chains: HashSet<_> = chains_of(items.iter().copied()).map(ByAddress).collect();
    let mut faults = Faults::new(Sources::of(design));
    let gaps = (nets.iter().flat_map(|net| &net.0.statements))
        .filter(|statement| is_open(statement) || open_pins.contains(&ByAddress(statement)));
    let open_chains =
        (pairs.iter().map(|pair| pair.chain)).filter(|&chain| chains.contains(&ByAddress(chain)));
    let open: HashSet<_> = (gaps.map(|statement| statement.span.as_ref()))
        .chain(open_chains.map(|chain| chain.span.as_ref()))
        .collect();
    for span in open {
        faults.report(Fault::OpenInInclude, span);
    }
    for OpenPair { chain, ends, joins } in pairs {
        if let Joins::Net(net) = joins
            && nets.contains(net)
            && !chains.contains(&ByAddress(*chain))
            && options.has(&net.0.name)
        {
            let [from, to] = ends.clone();
            let place = net.0.span.as_ref();
            let fault = Fault::ChainIntoInclude {
                from,
                to,
                net: net.0.name.clone(),
                place: place.map(|span| faults.sources.locate(span)),
            };
            faults.report(fault, chain.span.as_ref());
        }
    }
    settled(faults.found)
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

/// The nets of `design`, of its macros and of the files that it includes, in the order of the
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

fn chains_of<'a>(items: impl Iterator<Item = &'a Item>) -> impl Iterator<Item = &'a Chain> {
    items.flat_map(|item| {
        let (chain, parts) = match item {
            Item::Chain(chain) => (Some(chain), [].as_slice()),
            Item::Macro(source) => (None, source.items.as_slice()),
            _ => (None, [].as_slice()),
        };
        let parts = parts.iter().filter_map(|part| match part {
            MacroItem::Chain(chain) => Some(chain),
            _ => None,
        });
        chain.into_iter().chain(parts)
    })
}

/// `design` with each net as `net` gives it, and with the nets of `after` behind each chain.
/// `net` also gets the `place` statements beside the net. An included file stays as it is.
fn rewrite<'a>(
    design: &'a Design,
    net: impl Fn(&'a Net, &[&'a Placement]) -> Net,
    after: impl Fn(&'a Chain) -> Vec<Net>,
) -> Design {
    let places: Vec<_> = (design.all_items())
        .filter_map(|item| match item {
            Item::Place(place) => Some(place),
            _ => None,
        })
        .collect();
    let items = design.items.iter().flat_map(|item| match item {
        Item::Net(source) => vec![Item::Net(net(source, &places))],
        Item::Chain(chain) => iter::once(item.clone())
            .chain(after(chain).into_iter().map(Item::Net))
            .collect(),
        Item::Macro(source) => {
            let places: Vec<_> = (source.items.iter())
                .filter_map(|item| match item {
                    MacroItem::Place(place) => Some(place),
                    _ => None,
                })
                .collect();
            let items = source.items.iter().flat_map(|item| match item {
                MacroItem::Net(source) => vec![MacroItem::Net(net(source, &places))],
                MacroItem::Chain(chain) => iter::once(item.clone())
                    .chain(after(chain).into_iter().map(MacroItem::Net))
                    .collect(),
                _ => vec![item.clone()],
            });
            vec![Item::Macro(fasm::Macro {
                items: items.collect(),
                ..source.clone()
            })]
        }
        _ => vec![item.clone()],
    });
    Design {
        items: items.collect(),
        ..design.clone()
    }
}

/// `design` with one route for each gap to fill. A gap to the ports of every copy becomes one
/// route for each, and each open pair of a chain and each open pin gets a route.
fn write_gaps(design: &Design, elaborated: &Elaborated<'_>, options: &RouteOptions) -> Design {
    let Elaborated {
        pairs, open_pins, ..
    } = elaborated;
    let mut seen = HashSet::new();
    let mut routes: HashMap<ByAddress<'_, Net>, Vec<NetStatement>> = HashMap::new();
    let mut groups: Vec<(usize, Net, &Chain)> = Vec::new();
    let mut names: HashSet<_> = nets(design).map(|net| net.name.clone()).collect();
    for pair in pairs {
        let [from, to] = &pair.ends;
        if !seen.insert((ByAddress(pair.chain), [from.min(to), from.max(to)])) {
            continue;
        }
        let statement = NetStatement {
            kind: Some(NetStatementKind::Route(Route {
                start: RouteStart::Port(from.clone()),
                hops: vec![Hop {
                    link: Link::Gap,
                    step: Step::Port(to.clone()),
                }],
            })),
            comment: None,
            span: pair.chain.span.clone(),
        };
        match pair.joins {
            Joins::Net(net) => routes.entry(net).or_default().push(statement),
            Joins::New(group) => {
                let found = groups.iter_mut().find(|(known, ..)| *known == group);
                if let Some((_, net, _)) = found {
                    net.statements.push(statement);
                    continue;
                }
                let net = Net {
                    name: new_name(from, &mut names),
                    constant: None,
                    port: None,
                    fixed: false,
                    comment: None,
                    statements: vec![statement],
                    closing_comment: None,
                    span: pair.chain.span.clone(),
                };
                groups.push((group, net, pair.chain));
            }
        }
    }
    let with_gaps = |net, places: &[&Placement]| {
        let added = routes.get(&ByAddress(net)).into_iter().flatten().cloned();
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
            _ => fan_out(statement, places),
        };
        Net {
            statements: (net.statements.iter())
                .flat_map(with_pin)
                .chain(added)
                .collect(),
            ..net.clone()
        }
    };
    let new_nets = |chain: &Chain| {
        let nets = groups
            .iter()
            .filter(|(.., first)| std::ptr::eq(*first, chain));
        nets.map(|(_, net, _)| net.clone())
            .filter(|net| options.has(&net.name))
            .collect()
    };
    rewrite(design, with_gaps, new_nets)
}

/// The name for a net that starts at `port`, such as `seg[0].count_out[1]`.
fn new_name(port: &PortRef, names: &mut HashSet<String>) -> String {
    let CopyRef::One(copy) = &port.placement else {
        unreachable!("a chain joins one copy to the next");
    };
    let name = format!("{copy}.{}", port.port);
    let numbered = (2..).map(|number| format!("{name}.{number}"));
    let name = (iter::once(name.clone()).chain(numbered)).find(|name| !names.contains(name));
    let name = name.expect("a design has fewer nets than numbers");
    names.insert(name.clone());
    name
}

/// One route to each copy if `statement` has a gap to the ports of all of them. The first has
/// the whole path, and the others start at its last wire.
fn fan_out(statement: &NetStatement, places: &[&Placement]) -> Vec<NetStatement> {
    let Some(NetStatementKind::Route(route)) = &statement.kind else {
        return vec![statement.clone()];
    };
    let Some((
        Hop {
            link: Link::Gap,
            step:
                Step::Port(PortRef {
                    placement: CopyRef::All(array),
                    port,
                }),
        },
        path,
    )) = route.hops.split_last()
    else {
        return vec![statement.clone()];
    };
    let place = places.iter().find(|place| place.name == *array);
    let mut wire = match &route.start {
        RouteStart::Wire(name) => Some((name.clone(), 0)),
        _ => None,
    };
    for (index, hop) in path.iter().enumerate() {
        if let Step::Wire { tile, wire: name } = &hop.step {
            let tile = tile
                .clone()
                .or_else(|| wire.take().map(|(wire, _)| wire.tile));
            let tile = tile.expect("a wire of a route without faults has a tile");
            let name = name.clone();
            wire = Some((WireName { tile, wire: name }, index + 1));
        }
    }
    let branch = match wire {
        Some((wire, hops)) => (RouteStart::Wire(wire), &path[hops..]),
        None => (route.start.clone(), path),
    };
    let copies = place.into_iter().flat_map(|place| copy_names(place));
    let starts = iter::once((route.start.clone(), path)).chain(iter::repeat(branch));
    iter::zip(copies, starts)
        .enumerate()
        .map(|(index, (copy, (start, path)))| {
            let last = Hop {
                link: Link::Gap,
                step: Step::Port(PortRef {
                    placement: CopyRef::One(copy),
                    port: port.clone(),
                }),
            };
            let hops = path.iter().cloned().chain([last]).collect();
            NetStatement {
                comment: statement.comment.clone().filter(|_| index == 0),
                ..with_route(statement, Route { start, hops })
            }
        })
        .collect()
}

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
        (Step::Port(port), RouteStart::Port(name)) => port == name,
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
