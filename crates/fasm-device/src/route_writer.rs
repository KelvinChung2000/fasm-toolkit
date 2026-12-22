use crate::compile::RoutedNet;
use crate::flat::Driver;
use crate::route_reader::{Hop, Position, read_step};
use crate::{Constant, Device, NodeId, PipId, PipKind, WireId};
use fasm::{Link, Pin, Route, RouteStart, Step};
use rustc_hash::{FxHashMap, FxHashSet};

/// A route, and what it adds to its net.
pub(crate) struct Written<'a> {
    pub(crate) route: Route,
    pub(crate) sink: Option<&'a Pin>,
    pub(crate) end: WireId,
    pub(crate) pips: Vec<PipId>,
}

enum Start<'a> {
    Driver {
        pin: &'a Pin,
        wire: WireId,
    },
    /// `wire` is the tie-off of the constant that the route uses.
    Constant {
        constant: Constant,
        wire: WireId,
    },
    Wire(WireId),
}

/// The PIPs of a net as a tree. The nodes that a route has are in `reached`.
struct Tree<'a, 'n> {
    device: &'a Device,
    net: &'n RoutedNet<'a>,
    /// The wire of the driver, or the tie-offs of the constant, by their nodes.
    roots: FxHashMap<NodeId, WireId>,
    drivers: FxHashMap<NodeId, PipId>,
    reached: FxHashSet<NodeId>,
}

/// The routes of `net`, which has no faults. There is one for each sink, in their order, and
/// one for each branch without a sink. `sinks` has the wire of each sink.
pub(crate) fn routes<'a>(
    device: &'a Device,
    net: &RoutedNet<'a>,
    sinks: impl IntoIterator<Item = (&'a Pin, WireId)>,
) -> Vec<Written<'a>> {
    let mut tree = Tree::new(device, net);
    let mut written: Vec<_> = (sinks.into_iter())
        .map(|(pin, wire)| tree.route(wire, Some(pin)))
        .collect();
    if tree.is_complete() {
        return written;
    }
    let mut downhill: FxHashMap<NodeId, Vec<PipId>> = FxHashMap::default();
    for arc in &net.arcs {
        if !tree.roots.contains_key(&arc.source) {
            downhill.entry(arc.source).or_default().push(arc.pip.part);
        }
    }
    for arc in &net.arcs {
        if tree.has(arc.pip.part) {
            continue;
        }
        let mut last = arc.pip.part;
        while let Some(&next) = (downhill.get(&tree.destination(last)).into_iter().flatten())
            .find(|&&pip| !tree.has(pip))
        {
            last = next;
        }
        written.push(tree.route(device.endpoints(last).1, None));
    }
    written
}

impl<'a, 'n> Tree<'a, 'n> {
    fn new(device: &'a Device, net: &'n RoutedNet<'a>) -> Self {
        let roots = match net.driver {
            Driver::Pin { wire, .. } | Driver::Port { wire, .. } => (wire.into_iter())
                .map(|wire| (device.node(wire), wire))
                .collect(),
            Driver::Constant(constant) => (net.arcs.iter())
                .map(|arc| (arc.source, device.endpoints(arc.pip.part).0))
                .filter(|&(_, wire)| device.tie_off(wire) == Some(constant))
                .collect(),
        };
        Self {
            device,
            net,
            roots,
            drivers: (net.arcs.iter())
                .map(|arc| (arc.destination, arc.pip.part))
                .collect(),
            reached: FxHashSet::default(),
        }
    }

    fn destination(&self, pip: PipId) -> NodeId {
        self.device.node(self.device.endpoints(pip).1)
    }

    fn has(&self, pip: PipId) -> bool {
        self.reached.contains(&self.destination(pip))
    }

    fn is_complete(&self) -> bool {
        (self.net.arcs.iter()).all(|arc| self.reached.contains(&arc.destination))
    }

    /// The route to `end` from the driver, or from where it leaves the routes so far.
    fn route(&mut self, end: WireId, sink: Option<&'a Pin>) -> Written<'a> {
        let mut pips = Vec::new();
        let mut wire = end;
        let start = loop {
            let node = self.device.node(wire);
            let is_new = self.reached.insert(node);
            if let Some(&root) = self.roots.get(&node) {
                break match self.net.driver {
                    Driver::Constant(constant) => Start::Constant {
                        constant,
                        wire: root,
                    },
                    Driver::Pin { pin, .. } if is_new => Start::Driver { pin, wire: root },
                    Driver::Pin { .. } | Driver::Port { .. } => Start::Wire(wire),
                };
            }
            if !is_new {
                break Start::Wire(wire);
            }
            let pip = self.drivers[&node];
            pips.push(pip);
            (wire, _) = self.device.endpoints(pip);
        };
        pips.reverse();
        let route = self.text(&start, &pips, sink.map(|pin| (pin, end)));
        Written {
            route,
            sink,
            end,
            pips,
        }
    }

    /// The names of the route that stands for `pips` and ends at `sink`.
    fn text(&self, start: &Start<'_>, pips: &[PipId], sink: Option<(&Pin, WireId)>) -> Route {
        let mut tile = None;
        let start_name = match start {
            Start::Driver { pin, .. } => RouteStart::Pin((*pin).clone()),
            Start::Constant { constant, .. } => RouteStart::Constant(*constant),
            Start::Wire(wire) => {
                let name = self.device.wire_name(*wire);
                tile = Some(name.tile.clone());
                RouteStart::Wire(name)
            }
        };
        let steps = self
            .hops(start, pips, sink.map(|(_, wire)| wire))
            .into_iter();
        Route {
            start: start_name,
            hops: steps
                .map(|hop| match hop {
                    Hop::Pin(_) => {
                        let (pin, _) = sink.expect("only a sink ends a route at a pin");
                        Step::Pin(pin.clone())
                    }
                    Hop::Through(pip) => {
                        let through = (self.device.path_through(pip))
                            .expect("a through step has a PIP that passes through a site");
                        Step::Through {
                            site: through.site,
                            entry: through.entry,
                            exit: through.exit,
                        }
                    }
                    Hop::Wire(wire) => {
                        let name = self.device.wire_name(wire);
                        let is_new = tile.as_ref() != Some(&name.tile);
                        if is_new {
                            tile = Some(name.tile.clone());
                        }
                        Step::Wire {
                            tile: is_new.then_some(name.tile),
                            wire: name.wire,
                        }
                    }
                })
                .map(|step| fasm::Hop {
                    link: Link::Path,
                    step,
                })
                .collect(),
        }
    }

    /// The fewest steps, taken one after the other, that the reader turns into `pips`. Each
    /// PIP with bits or through a site has its own step.
    fn hops(&self, start: &Start<'_>, pips: &[PipId], sink: Option<WireId>) -> Vec<Hop> {
        let device = self.device;
        let (mut position, mut unnamed_tie_off) = match *start {
            Start::Driver { wire, .. } | Start::Wire(wire) => (Position::Wire(wire), None),
            Start::Constant { constant, wire } => (Position::Constant(constant), Some(wire)),
        };
        let mut rest = pips;
        let mut hops = Vec::new();
        while !rest.is_empty() || sink.is_some() {
            let has_own_step = |&pip: &PipId| {
                device.kind(pip) == PipKind::Programmable || device.site_through(pip).is_some()
            };
            let (farthest, last) = match (rest.iter().position(has_own_step), sink) {
                (Some(place), _) => (place + 1, None),
                (None, sink) => (rest.len(), sink),
            };
            let to_wires = (1..=farthest).rev().map(|count| {
                let pip = rest[count - 1];
                let hop = match device.site_through(pip) {
                    Some(_) => Hop::Through(pip),
                    None => Hop::Wire(device.endpoints(pip).1),
                };
                (hop, count)
            });
            let found = (last.map(|wire| (Hop::Pin(wire), rest.len())).into_iter())
                .chain(to_wires)
                .find_map(|(hop, count)| {
                    let reached = read_step(device, position, hop).ok()?;
                    (reached.pips == rest[..count]).then_some((hop, count, reached.position))
                });
            let Some((hop, count, next)) = found else {
                let wire = (unnamed_tie_off.take())
                    .or_else(|| rest.first().map(|&pip| device.endpoints(pip).0))
                    .filter(|&wire| position != Position::Wire(wire))
                    .expect("the reader takes the PIP from the wire that the route named last");
                hops.push(Hop::Wire(wire));
                position = Position::Wire(wire);
                continue;
            };
            hops.push(hop);
            (rest, position) = (&rest[count..], next);
            unnamed_tie_off = None;
            if matches!(hop, Hop::Pin(_)) {
                break;
            }
        }
        hops
    }
}
