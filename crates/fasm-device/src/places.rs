use crate::compile::{Arc, Bits, Checked, RoutedNet, pip_bits};
use crate::elaborate::GapRoute;
use crate::fault::Sources;
use crate::flat::{Driver, Placed, Placement, way_points};
use crate::relocation::Relocation;
use crate::reserve::{Bound, Keep};
use crate::route::{Direction, Search, Space};
use crate::route_reader::{Hop, Position};
use crate::{Constant, Device, NodeId, Obstacle, Occupancy, PipId, PipKind, WireDriver, WireId};
use fasm::{Link, Version};
use num_bigint::BigUint;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// The number of paths that a search takes before it gives up on copies that block each other.
const MAX_TRIES: usize = 1000;

/// A design, or a macro where it is written, with its nets as far as they are routed.
pub(crate) struct Context<'a> {
    pub(crate) sources: Sources<'a>,
    device: &'a Device,
    placement: Placement<'a>,
    occupancy: Occupancy<'a>,
    bits: Option<Bits<'a>>,
    nets: Vec<RoutedNet<'a>>,
    /// The net that drives each node, or that needs it to route to one of its ends.
    users: FxHashMap<NodeId, usize>,
}

/// One place of a gap.
#[derive(Clone)]
pub(crate) struct Place {
    pub(crate) context: usize,
    pub(crate) net: usize,
    pub(crate) relocation: Relocation,
    pub(crate) start: Position,
    pub(crate) sink: Hop,
}

/// A path for a gap at the first of its places.
pub(crate) struct Found {
    /// The PIPs that the net already has, from the start of the gap to where the path leaves
    /// the net.
    pub(crate) known: Vec<PipId>,
    pub(crate) new: Vec<PipId>,
}

/// Why no path fills a gap.
pub(crate) struct NoPath {
    /// The place in the list that has the obstacle.
    pub(crate) place: usize,
    /// `None` if the device has no path that a search can take.
    pub(crate) obstacle: Option<Obstacle>,
}

/// What a path may not use, so that it does not block itself.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Ban {
    /// Every PIP to this node of each place.
    Into(Vec<NodeId>),
    Pip(PipId),
}

/// The nodes that a net already has after the start of a gap, one for each place.
struct Known {
    nodes: Vec<NodeId>,
    pip: Option<PipId>,
    before: Option<usize>,
}

/// The parts of the device that are free at every place of a gap.
#[derive(Clone, Copy)]
struct FreeParts<'p, 'a> {
    contexts: &'p [Context<'a>],
    places: &'p [Place],
    bans: &'p [Ban],
    /// Whether the search looks at the device alone.
    is_bare: bool,
}

/// Whether a search can take `pip` in an empty device.
fn is_searched(pip: PipId, device: &Device) -> bool {
    !device.needs_other_tiles(pip) && device.kind(pip) != PipKind::Undocumented
}

/// The node that every path to `node` goes through, if there is one.
fn only_node_before(device: &Device, node: NodeId) -> Option<NodeId> {
    let pips = device.uphill(node);
    let mut sources = (pips.into_iter())
        .filter(|&pip| is_searched(pip, device))
        .map(|pip| device.node(device.endpoints(pip).0));
    let first = sources.next()?;
    sources.all(|source| source == first).then_some(first)
}

impl<'a> Context<'a> {
    pub(crate) fn new(
        checked: Checked<'a>,
        gaps: &[GapRoute<'a>],
        sources: Sources<'a>,
        device: &'a Device,
    ) -> Self {
        let Checked {
            placement,
            nets,
            occupancy,
            bits,
            ..
        } = checked;
        let mut users = FxHashMap::default();
        for (index, net) in nets.iter().enumerate() {
            users.extend(net.arcs.iter().map(|arc| (arc.destination, index)));
        }
        let mut need = |wire, net| {
            users.entry(device.node(wire)).or_insert(net);
        };
        for (index, net) in nets.iter().enumerate() {
            if let Driver::Pin { wire, .. } | Driver::Port { wire, .. } = net.driver {
                wire.into_iter().for_each(|wire| need(wire, index));
            }
            let sinks = net.sinks.iter();
            sinks
                .filter_map(|sink| placement.pin(sink.part, device).ok())
                .chain(net.loose_wires.iter().map(|start| start.part.0))
                .for_each(|wire| need(wire, index));
        }
        let mut ends = Vec::new();
        for gap in gaps {
            let (start, hops) = way_points(device, &placement, &gap.route);
            if let Position::Wire(wire) = start {
                need(wire, gap.net);
            }
            for (hop, step) in hops.into_iter().zip(&gap.route.hops) {
                need(hop.entry(device), gap.net);
                need(hop.exit(device), gap.net);
                if step.link == Link::Gap {
                    ends.push((device.node(hop.entry(device)), gap.net));
                }
            }
        }
        for (mut node, net) in ends {
            while let Some(before) = only_node_before(device, node)
                && !users.contains_key(&before)
            {
                users.insert(before, net);
                node = before;
            }
        }
        Self {
            sources,
            device,
            placement,
            occupancy,
            bits,
            nets,
            users,
        }
    }

    pub(crate) fn way_points(&self, gap: &GapRoute<'_>) -> (Position, Vec<Hop>) {
        way_points(self.device, &self.placement, &gap.route)
    }

    fn is_free(&self, pip: PipId, net: usize) -> bool {
        let device = self.device;
        let node = device.node(device.endpoints(pip).1);
        self.occupancy.is_free(pip)
            && self.users.get(&node).is_none_or(|&user| user == net)
            && (self.bits.as_ref()).is_none_or(|bits| bits.agrees(pip, device))
    }

    /// Why `net` cannot have `pip`.
    fn obstacle(&self, pip: PipId, net: usize) -> Option<Obstacle> {
        let device = self.device;
        if !is_searched(pip, device) {
            let pip = device.pip_name(pip);
            return Some(Obstacle::Unsearched { pip });
        }
        let (_, wire) = device.endpoints(pip);
        let place = |keep: &Keep| keep.span.as_ref().map(|span| self.sources.locate(span));
        if let Some(obstacle) = self.node_obstacle(wire, net) {
            return Some(obstacle);
        }
        if let Some(keep) = self.occupancy.reservations.of_pip(pip) {
            return Some(Obstacle::ProhibitedPip {
                pip: device.pip_name(pip),
                place: place(keep),
            });
        }
        if let Some(site) = device.site_through(pip) {
            let name = device.site_name(site).to_owned();
            if let Some(holder) = self.occupancy.sites.get(&site) {
                let holder = holder.clone();
                return Some(Obstacle::UsedSite { site: name, holder });
            }
            let reservations = &self.occupancy.reservations;
            if let Some(keep) = reservations.of_site(site, Bound::New, device) {
                return Some(Obstacle::ReservedSite {
                    site: name,
                    keeper: keep.keeper,
                    place: place(keep),
                });
            }
        }
        (!self.is_free(pip, net)).then(|| Obstacle::OtherBits {
            pip: device.pip_name(pip),
        })
    }

    fn node_obstacle(&self, wire: WireId, net: usize) -> Option<Obstacle> {
        let (device, node) = (self.device, self.device.node(wire));
        let name = || device.wire_name(wire);
        if let Some(driver) = self.occupancy.drivers.get(&node) {
            let driver = driver.clone();
            return Some(Obstacle::Driven {
                wire: name(),
                driver,
            });
        }
        if let Some(&user) = self.users.get(&node)
            && user != net
        {
            let net = self.nets[user].net.to_owned();
            return Some(Obstacle::Needed { wire: name(), net });
        }
        let reservations = &self.occupancy.reservations;
        let (keep, wire) = reservations.of_node(node, Bound::New, device)?;
        Some(Obstacle::Reserved {
            wire: device.wire_name(wire),
            keeper: keep.keeper,
            place: (keep.span.as_ref()).map(|span| self.sources.locate(span)),
        })
    }

    fn add(&mut self, pip: PipId, net: usize) {
        let device = self.device;
        let (source, destination) = device.endpoints(pip);
        let (source, destination) = (device.node(source), device.node(destination));
        let driver = WireDriver::Pip {
            pip: device.pip_name(pip),
            net: self.nets[net].net.to_owned(),
            version: Version::V2,
        };
        self.occupancy.drivers.insert(destination, driver);
        self.users.insert(destination, net);
        if let Some(bits) = &mut self.bits {
            for part in device.pip_features(pip) {
                bits.set(Placed { part, span: None }, &BigUint::from(1u8), device);
            }
        }
        self.nets[net].arcs.push(Arc {
            pip: Placed {
                part: pip,
                span: None,
            },
            source,
            destination,
        });
    }
}

impl FreeParts<'_, '_> {
    fn moved(&self, pip: PipId) -> impl Iterator<Item = Option<PipId>> {
        let device = self.device();
        (self.places.iter()).map(move |place| place.relocation.pip(pip, device))
    }

    /// Whether two places of one context have the same node.
    fn has_shared_node(&self, nodes: &[NodeId]) -> bool {
        nodes.iter().enumerate().any(|(index, node)| {
            (0..index).any(|other| {
                nodes[other] == *node && self.places[other].context == self.places[index].context
            })
        })
    }

    fn is_banned(&self, pip: PipId, destination: &[NodeId]) -> bool {
        self.bans.iter().any(|ban| match ban {
            Ban::Into(nodes) => nodes == destination,
            Ban::Pip(banned) => *banned == pip,
        })
    }

    /// The nodes that each place would drive with `pip`.
    fn destination(&self, pip: PipId) -> Vec<NodeId> {
        let device = self.device();
        self.moved(pip)
            .flatten()
            .map(|pip| device.node(device.endpoints(pip).1))
            .collect()
    }

    /// Two parts of `path` that cannot both stay, if it blocks itself.
    fn clash(&self, path: &[PipId]) -> Option<[Ban; 2]> {
        let device = self.device();
        let mut drivers = FxHashMap::default();
        let mut bits = FxHashMap::default();
        for &pip in path {
            for (place, moved) in self.places.iter().zip(self.moved(pip)) {
                let moved = moved.expect("a path has its PIPs at every place");
                let node = device.node(device.endpoints(moved).1);
                if let Some(other) = drivers.insert((place.context, node), pip) {
                    return Some([other, pip].map(|pip| Ban::Into(self.destination(pip))));
                }
                for (bit, value) in pip_bits(moved, device) {
                    let (first, other) =
                        *(bits.entry((place.context, bit))).or_insert((value, pip));
                    if first != value {
                        return Some([other, pip].map(Ban::Pip));
                    }
                }
            }
        }
        None
    }

    fn constant(&self) -> Option<Constant> {
        match self.places[0].start {
            Position::Constant(constant) => Some(constant),
            Position::Wire(_) => None,
        }
    }

    /// The first path with the fewest PIPs that is free at every place.
    fn path(&self, start: &[Vec<NodeId>]) -> Result<Vec<PipId>, Unfilled> {
        let device = self.device();
        let sink: Vec<_> = (self.places.iter())
            .map(|place| device.node(place.sink.entry(device)))
            .collect();
        if start.contains(&sink) {
            return Ok(Vec::new());
        }
        let take = |bans: &[Ban]| {
            let FreeParts {
                contexts,
                places,
                is_bare,
                ..
            } = *self;
            let parts = FreeParts {
                contexts,
                places,
                bans,
                is_bare,
            };
            let is_constant = self.constant().is_some();
            let search = Search::new(parts, start, is_constant, sink.clone(), usize::MAX)?;
            search.paths().next()
        };
        let mut found = vec![(take(&[]).ok_or(Unfilled::Blocked)?, Vec::new())];
        let mut open = BinaryHeap::from([Reverse((found[0].0.len(), 0))]);
        while let Some(Reverse((_, index))) = open.pop() {
            let Some(mut bans) = self.clash(&found[index].0).map(Vec::from) else {
                return Ok(found.swap_remove(index).0);
            };
            bans.dedup();
            for ban in bans {
                if found.len() == MAX_TRIES {
                    return Err(Unfilled::GaveUp);
                }
                let mut bans = found[index].1.clone();
                bans.push(ban);
                if let Some(path) = take(&bans) {
                    open.push(Reverse((path.len(), found.len())));
                    found.push((path, bans));
                }
            }
        }
        Err(Unfilled::Blocked)
    }
}

enum Unfilled {
    Blocked,
    GaveUp,
}

impl Space for FreeParts<'_, '_> {
    fn width(&self) -> usize {
        self.places.len()
    }

    fn device(&self) -> &Device {
        self.contexts[0].device
    }

    fn step(
        &self,
        direction: Direction,
        nodes: &[NodeId],
        pip: PipId,
        next: &mut Vec<NodeId>,
    ) -> bool {
        let device = self.device();
        if !is_searched(pip, device) {
            return false;
        }
        for (index, place) in self.places.iter().enumerate() {
            let Some(moved) = place.relocation.pip(pip, device) else {
                return false;
            };
            let (near, far) = direction.order(device.endpoints(moved));
            let is_free = self.is_bare || self.contexts[place.context].is_free(moved, place.net);
            if !is_free || (index > 0 && device.node(near) != nodes[index]) {
                return false;
            }
            next.push(device.node(far));
        }
        let destination = match direction {
            Direction::Downhill => next,
            Direction::Uphill => nodes,
        };
        !self.has_shared_node(destination) && !self.is_banned(pip, destination)
    }

    fn is_tied(&self, pip: PipId) -> bool {
        let device = self.device();
        let Some(constant) = self.constant() else {
            return false;
        };
        self.places.iter().zip(self.moved(pip)).all(|(place, pip)| {
            let source = pip.map(|pip| device.endpoints(pip).0);
            source.is_some_and(|source| {
                let occupancy = &self.contexts[place.context].occupancy;
                device.tie_off(source) == Some(constant)
                    && (self.is_bare || !occupancy.is_reserved(device.node(source)))
            })
        })
    }
}

/// The nodes that the net of a gap reaches from the start of the gap at every place.
fn known_nodes(contexts: &[Context<'_>], places: &[Place]) -> Vec<Known> {
    let first = &places[0];
    let context = &contexts[first.context];
    let device = context.device;
    let arcs = &context.nets[first.net].arcs;
    let mut downhill: FxHashMap<NodeId, Vec<PipId>> = FxHashMap::default();
    for arc in arcs {
        downhill.entry(arc.source).or_default().push(arc.pip.part);
    }
    let step = |nodes: Option<&[NodeId]>, pip| {
        let moved = places.iter().enumerate().map(|(index, place)| {
            let pip = place.relocation.pip(pip, device)?;
            let (source, destination) = device.endpoints(pip);
            let node = device.node(destination);
            let is_joined = nodes.is_none_or(|nodes| nodes[index] == device.node(source));
            let has_node = contexts[place.context].users.get(&node) == Some(&place.net);
            (is_joined && has_node).then_some(node)
        });
        moved.collect::<Option<Vec<_>>>()
    };
    let start: Option<Vec<_>> = (places.iter())
        .map(|place| match place.start {
            Position::Wire(wire) => Some(device.node(wire)),
            Position::Constant(_) => None,
        })
        .collect();
    let mut known: Vec<Known> = match (start, first.start) {
        (Some(nodes), _) => vec![Known {
            nodes,
            pip: None,
            before: None,
        }],
        (None, Position::Constant(constant)) => (arcs.iter())
            .map(|arc| arc.pip.part)
            .filter(|&pip| device.tie_off(device.endpoints(pip).0) == Some(constant))
            .filter_map(|pip| {
                Some(Known {
                    nodes: step(None, pip)?,
                    pip: Some(pip),
                    before: None,
                })
            })
            .collect(),
        (None, Position::Wire(_)) => unreachable!("a gap has one start at all its places"),
    };
    let mut seen: FxHashSet<_> = known.iter().map(|known| known.nodes[0]).collect();
    let mut waiting: VecDeque<_> = (0..known.len()).collect();
    while let Some(before) = waiting.pop_front() {
        let pips = downhill.get(&known[before].nodes[0]);
        for &pip in pips.into_iter().flatten() {
            let Some(nodes) = step(Some(&known[before].nodes), pip) else {
                continue;
            };
            if seen.insert(nodes[0]) {
                waiting.push_back(known.len());
                known.push(Known {
                    nodes,
                    pip: Some(pip),
                    before: Some(before),
                });
            }
        }
    }
    known
}

fn way_to(known: &[Known], node: NodeId) -> Vec<PipId> {
    let mut way = Vec::new();
    let mut next = known.iter().position(|known| known.nodes[0] == node);
    while let Some(index) = next {
        way.extend(known[index].pip);
        next = known[index].before;
    }
    way.reverse();
    way
}

/// Finds a path for a gap that holds at all `places`, and adds it to its nets.
pub(crate) fn fill(contexts: &mut [Context<'_>], places: &[Place]) -> Result<Found, Box<NoPath>> {
    let device = contexts[0].device;
    let known = known_nodes(contexts, places);
    let sink: Vec<_> = (places.iter())
        .map(|place| device.node(place.sink.entry(device)))
        .collect();
    if known.iter().any(|known| known.nodes == sink) {
        return Ok(Found {
            known: way_to(&known, sink[0]),
            new: Vec::new(),
        });
    }
    let start = |count: usize| -> Vec<_> {
        (known.iter())
            .map(|known| known.nodes[..count].to_vec())
            .collect()
    };
    let parts = FreeParts {
        contexts,
        places,
        bans: &[],
        is_bare: false,
    };
    let Ok(new) = parts.path(&start(places.len())) else {
        return Err(no_path(&parts, start).into());
    };
    let leaves = device.node(device.endpoints(new[0]).0);
    let moved: Vec<_> = (new.iter())
        .flat_map(|&pip| places.iter().zip(parts.moved(pip)))
        .map(|(place, pip)| (place, pip.expect("a path has its PIPs at every place")))
        .collect();
    for (place, pip) in moved {
        contexts[place.context].add(pip, place.net);
    }
    Ok(Found {
        known: way_to(&known, leaves),
        new,
    })
}

/// Finds the first place that leaves no path, and what is there on the best one before it.
fn no_path(parts: &FreeParts<'_, '_>, start: impl Fn(usize) -> Vec<Vec<NodeId>>) -> NoPath {
    let device = parts.device();
    let mut before = None;
    for count in 1..=parts.places.len() {
        let place = count - 1;
        let some = FreeParts {
            places: &parts.places[..count],
            ..*parts
        };
        match some.path(&start(count)) {
            Ok(path) => {
                before = Some(path);
                continue;
            }
            Err(Unfilled::GaveUp) => {
                let obstacle = Some(Obstacle::Unsettled { paths: MAX_TRIES });
                return NoPath { place, obstacle };
            }
            Err(Unfilled::Blocked) => {}
        }
        let Place {
            context,
            net,
            relocation,
            sink,
            ..
        } = &parts.places[place];
        let context = &parts.contexts[*context];
        if let Some(obstacle) = context.node_obstacle(sink.entry(device), *net) {
            let obstacle = Some(obstacle);
            return NoPath { place, obstacle };
        }
        let bare = FreeParts {
            is_bare: true,
            ..some
        };
        let shortest = before.or_else(|| bare.path(&start(count)).ok());
        let obstacle = shortest.map(|path| {
            let mut own = path.iter().map(|&pip| match relocation.pip(pip, device) {
                Some(moved) => context.obstacle(moved, *net),
                None => Some(Obstacle::Missing {
                    pip: device.pip_name(pip),
                }),
            });
            let on_the_whole = || match some.clash(&path) {
                Some(_) => Obstacle::Shared,
                None => Obstacle::Apart,
            };
            own.find_map(|found| found).unwrap_or_else(on_the_whole)
        });
        return NoPath { place, obstacle };
    }
    unreachable!("a list of places without a path has a first place without one")
}
