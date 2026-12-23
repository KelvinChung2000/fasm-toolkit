use crate::compile::{Arc, Bits, Checked, RoutedNet, pip_bits};
use crate::fault::Sources;
use crate::flat::{Driver, Placed, Placement, way_points};
use crate::prohibit::Prohibition;
use crate::route::{Search, Space};
use crate::route_reader::{Hop, Position};
use crate::{
    Constant, Device, Location, NodeId, Obstacle, Occupancy, PipId, PipKind, WireDriver, WireId,
};
use fasm::{Link, Route, Version};
use num_bigint::BigUint;
use rustc_hash::{FxHashMap, FxHashSet};
use std::cmp::Reverse;
use std::collections::{BinaryHeap, VecDeque};

/// The number of paths that a search takes before it gives up on paths that block themselves.
const MAX_TRIES: usize = 1000;

/// A design with its nets as far as they are routed.
pub(crate) struct Router<'a> {
    sources: Sources<'a>,
    device: &'a Device,
    placement: Placement<'a>,
    occupancy: Occupancy<'a>,
    bits: Option<Bits<'a>>,
    nets: Vec<RoutedNet<'a>>,
    /// The net that drives each node, or that needs it to route to one of its ends.
    users: FxHashMap<NodeId, usize>,
}

/// A gap of the net at the place `net`.
#[derive(Clone, Copy)]
pub(crate) struct Gap {
    pub(crate) net: usize,
    pub(crate) start: Position,
    pub(crate) sink: Hop,
}

/// A path for a gap.
pub(crate) struct Found {
    /// The PIPs that the net already has, from the start of the gap to where the path leaves
    /// the net.
    pub(crate) known: Vec<PipId>,
    pub(crate) new: Vec<PipId>,
}

/// A node that a net already has after the start of a gap.
struct Known {
    node: NodeId,
    pip: Option<PipId>,
    before: Option<usize>,
}

/// The parts of the device that are free for a gap.
#[derive(Clone, Copy)]
struct FreeParts<'p, 'a> {
    router: &'p Router<'a>,
    gap: Gap,
    /// The PIPs that a path may not use, so that it does not block itself.
    bans: &'p [PipId],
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

impl<'a> Router<'a> {
    /// `gaps` has each route with a gap, and the place of its net.
    pub(crate) fn new<'r>(
        checked: Checked<'a>,
        gaps: impl IntoIterator<Item = (usize, &'r Route)>,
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
            if let Driver::Pin {
                wire: Some(wire), ..
            } = net.driver
            {
                need(wire, index);
            }
            let sinks = net.sinks.iter();
            sinks
                .filter_map(|sink| placement.pin(sink.part, device).ok())
                .chain(net.loose_wires.iter().map(|start| start.part.0))
                .for_each(|wire| need(wire, index));
        }
        let mut ends = Vec::new();
        for (net, route) in gaps {
            let (start, hops) = way_points(device, &placement, route);
            if let Position::Wire(wire) = start {
                need(wire, net);
            }
            for (hop, step) in hops.into_iter().zip(&route.hops) {
                need(hop.entry(device), net);
                need(hop.exit(device), net);
                if step.link == Link::Gap {
                    ends.push((device.node(hop.entry(device)), net));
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

    pub(crate) fn way_points(&self, route: &Route) -> (Position, Vec<Hop>) {
        way_points(self.device, &self.placement, route)
    }

    fn is_free(&self, pip: PipId, net: usize) -> bool {
        let device = self.device;
        let node = device.node(device.endpoints(pip).1);
        self.occupancy.is_free(pip)
            && self.users.get(&node).is_none_or(|&user| user == net)
            && (self.bits.as_ref()).is_none_or(|bits| bits.agrees(pip, device))
    }

    fn located(&self, prohibition: &Prohibition) -> Option<Location> {
        let span = prohibition.span.as_ref();
        span.map(|span| self.sources.locate(span))
    }

    /// Why `net` cannot have `pip`.
    fn obstacle(&self, pip: PipId, net: usize) -> Option<Obstacle> {
        let device = self.device;
        if !is_searched(pip, device) {
            let pip = device.pip_name(pip);
            return Some(Obstacle::Unsearched { pip });
        }
        let (_, wire) = device.endpoints(pip);
        if let Some(obstacle) = self.node_obstacle(wire, net) {
            return Some(obstacle);
        }
        let prohibited = &self.occupancy.prohibited;
        if let Some(prohibition) = prohibited.of_pip(pip) {
            return Some(Obstacle::ProhibitedPip {
                pip: device.pip_name(pip),
                place: self.located(prohibition),
            });
        }
        if let Some(site) = device.site_through(pip) {
            let name = device.site_name(site).to_owned();
            if let Some(holder) = self.occupancy.sites.get(&site) {
                let holder = holder.clone();
                return Some(Obstacle::UsedSite { site: name, holder });
            }
            if let Some(prohibition) = prohibited.of_site(site, device) {
                let place = self.located(prohibition);
                return Some(Obstacle::ProhibitedSite { site: name, place });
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
        self.prohibition(node)
    }

    fn prohibition(&self, node: NodeId) -> Option<Obstacle> {
        let (prohibition, wire) = self.occupancy.prohibited.of_node(node, self.device)?;
        Some(Obstacle::ProhibitedWire {
            wire: self.device.wire_name(wire),
            place: self.located(prohibition),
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

    /// The nodes that the net of `gap` reaches from its start.
    fn known(&self, gap: Gap) -> Vec<Known> {
        let device = self.device;
        let arcs = &self.nets[gap.net].arcs;
        let mut downhill: FxHashMap<NodeId, Vec<PipId>> = FxHashMap::default();
        for arc in arcs {
            downhill.entry(arc.source).or_default().push(arc.pip.part);
        }
        let destination = |pip| device.node(device.endpoints(pip).1);
        let mut known: Vec<_> = match gap.start {
            Position::Wire(wire) => vec![Known {
                node: device.node(wire),
                pip: None,
                before: None,
            }],
            Position::Constant(constant) => (arcs.iter())
                .map(|arc| arc.pip.part)
                .filter(|&pip| device.tie_off(device.endpoints(pip).0) == Some(constant))
                .map(|pip| Known {
                    node: destination(pip),
                    pip: Some(pip),
                    before: None,
                })
                .collect(),
        };
        let mut seen: FxHashSet<_> = known.iter().map(|known| known.node).collect();
        let mut waiting: VecDeque<_> = (0..known.len()).collect();
        while let Some(before) = waiting.pop_front() {
            for &pip in downhill.get(&known[before].node).into_iter().flatten() {
                let node = destination(pip);
                if seen.insert(node) {
                    waiting.push_back(known.len());
                    known.push(Known {
                        node,
                        pip: Some(pip),
                        before: Some(before),
                    });
                }
            }
        }
        known
    }

    /// Finds a path for `gap` and adds it to its net. The error has what is in the way, or
    /// `None` if the device has no path that a search can take.
    pub(crate) fn fill(&mut self, gap: Gap) -> Result<Found, Box<Option<Obstacle>>> {
        let device = self.device;
        let known = self.known(gap);
        let sink = device.node(gap.sink.entry(device));
        if known.iter().any(|known| known.node == sink) {
            return Ok(Found {
                known: way_to(&known, sink),
                new: Vec::new(),
            });
        }
        let start: Vec<_> = known.iter().map(|known| known.node).collect();
        let parts = FreeParts {
            router: self,
            gap,
            bans: &[],
            is_bare: false,
        };
        let new = match parts.path(&start, sink) {
            Ok(new) => new,
            Err(Unfilled::GaveUp) => {
                return Err(Box::new(Some(Obstacle::Unsettled { paths: MAX_TRIES })));
            }
            Err(Unfilled::Blocked) => return Err(Box::new(parts.obstacle(&start, sink))),
        };
        for &pip in &new {
            self.add(pip, gap.net);
        }
        let leaves = device.node(device.endpoints(new[0]).0);
        Ok(Found {
            known: way_to(&known, leaves),
            new,
        })
    }
}

enum Unfilled {
    Blocked,
    GaveUp,
}

impl FreeParts<'_, '_> {
    /// Two PIPs of `path` that give a bit different values.
    fn clash(&self, path: &[PipId]) -> Option<[PipId; 2]> {
        let mut bits = FxHashMap::default();
        for &pip in path {
            for (bit, value) in pip_bits(pip, self.router.device) {
                let (first, other) = *bits.entry(bit).or_insert((value, pip));
                if first != value {
                    return Some([other, pip]);
                }
            }
        }
        None
    }

    fn constant(&self) -> Option<Constant> {
        match self.gap.start {
            Position::Constant(constant) => Some(constant),
            Position::Wire(_) => None,
        }
    }

    /// The first free path with the fewest PIPs.
    fn path(&self, start: &[NodeId], sink: NodeId) -> Result<Vec<PipId>, Unfilled> {
        let take = |bans: &[PipId]| {
            let parts = FreeParts {
                router: self.router,
                gap: self.gap,
                bans,
                is_bare: self.is_bare,
            };
            let is_constant = self.constant().is_some();
            let search = Search::new(parts, start, is_constant, sink, usize::MAX)?;
            search.paths().next()
        };
        let mut found = vec![(take(&[]).ok_or(Unfilled::Blocked)?, Vec::new())];
        let mut open = BinaryHeap::from([Reverse((found[0].0.len(), 0))]);
        while let Some(Reverse((_, index))) = open.pop() {
            let Some(clash) = self.clash(&found[index].0) else {
                return Ok(found.swap_remove(index).0);
            };
            for ban in clash {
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

    /// What is on the shortest path of the device, if that has one.
    fn obstacle(&self, start: &[NodeId], sink: NodeId) -> Option<Obstacle> {
        let Self { router, gap, .. } = *self;
        let device = router.device;
        if let Some(obstacle) = router.node_obstacle(gap.sink.entry(device), gap.net) {
            return Some(obstacle);
        }
        let bare = FreeParts {
            is_bare: true,
            ..*self
        };
        let path = bare.path(start, sink).ok()?;
        let tie_off = path
            .first()
            .filter(|_| self.constant().is_some())
            .map(|&pip| device.node(device.endpoints(pip).0));
        let of_start = tie_off.and_then(|node| router.prohibition(node));
        let mut of_pips = path.iter().map(|&pip| router.obstacle(pip, gap.net));
        Some(
            of_start
                .or_else(|| of_pips.find_map(|found| found))
                .unwrap_or(Obstacle::Shared),
        )
    }
}

impl Space for FreeParts<'_, '_> {
    fn device(&self) -> &Device {
        self.router.device
    }

    fn is_free(&self, pip: PipId) -> bool {
        is_searched(pip, self.router.device)
            && !self.bans.contains(&pip)
            && (self.is_bare || self.router.is_free(pip, self.gap.net))
    }

    fn is_tied(&self, pip: PipId) -> bool {
        let Self { router, .. } = self;
        let (source, _) = router.device.endpoints(pip);
        self.constant()
            .is_some_and(|constant| router.device.tie_off(source) == Some(constant))
            && (self.is_bare || !router.occupancy.is_prohibited(router.device.node(source)))
    }
}

fn way_to(known: &[Known], node: NodeId) -> Vec<PipId> {
    let mut way = Vec::new();
    let mut next = known.iter().position(|known| known.node == node);
    while let Some(index) = next {
        way.extend(known[index].pip);
        next = known[index].before;
    }
    way.reverse();
    way
}
