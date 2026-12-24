use crate::compile::RoutedNet;
use crate::flat::Driver;
use crate::placement::{Placed, Placement};
use crate::route_reader::{FoundStep, Position, read_step};
use fasm_device::{Device, NodeId, PipId, PipKind, WireId, is_name};
use fasmpp::{Hop, Link, Pin, Route, RouteStart, Step};
use rustc_hash::{FxHashMap, FxHashSet};

/// The PIPs of a net as a tree. The nodes that a route has are in `reached`.
struct Tree<'a, 'n> {
    device: &'a Device,
    net: &'n RoutedNet<'a>,
    drivers: FxHashMap<NodeId, PipId>,
    reached: FxHashSet<NodeId>,
}

/// The routes of `net`, which has no faults. There is one for each sink, in their order, and
/// one for each branch without a sink.
pub(crate) fn routes<'a>(
    device: &'a Device,
    net: &RoutedNet<'a>,
    placement: &Placement<'_>,
) -> Vec<Route> {
    let mut tree = Tree::new(device, net);
    let mut written: Vec<_> = (net.sinks.iter())
        .map(|&Placed { part: pin, .. }| {
            let wire = placement.pin(pin, device);
            let wire = wire.expect("the pins of a net without faults are known");
            tree.route(wire, Some(pin))
        })
        .collect();
    if tree.is_complete() {
        return written;
    }
    let mut downhill: FxHashMap<NodeId, Vec<PipId>> = FxHashMap::default();
    for routed in &net.pips {
        if !net.roots.contains_key(&routed.source) {
            downhill
                .entry(routed.source)
                .or_default()
                .push(routed.pip.part);
        }
    }
    let after = |pip| (downhill.get(&device.destination_node(pip)).into_iter()).flatten();
    for routed in &net.pips {
        if tree.has(routed.pip.part) {
            continue;
        }
        let mut last = routed.pip.part;
        while let Some(&next) = after(last).find(|&&pip| !tree.has(pip)) {
            last = next;
        }
        written.push(tree.route(device.endpoints(last).1, None));
    }
    written
}

impl<'a, 'n> Tree<'a, 'n> {
    fn new(device: &'a Device, net: &'n RoutedNet<'a>) -> Self {
        Self {
            device,
            net,
            drivers: (net.pips.iter())
                .map(|routed| (routed.destination, routed.pip.part))
                .collect(),
            reached: FxHashSet::default(),
        }
    }

    fn has(&self, pip: PipId) -> bool {
        self.reached.contains(&self.device.destination_node(pip))
    }

    /// Whether FASM++ can write the name of `wire`. A device checks only the wires of PIPs.
    fn is_writable(&self, wire: WireId) -> bool {
        is_name(&self.device.wire_name(wire).wire)
    }

    fn is_complete(&self) -> bool {
        (self.net.pips.iter()).all(|routed| self.reached.contains(&routed.destination))
    }

    /// The route to `end` from the driver, or from where it leaves the routes so far.
    fn route(&mut self, end: WireId, sink: Option<&Pin>) -> Route {
        let mut pips = Vec::new();
        let mut wire = end;
        let device = self.device;
        let at_wire = |wire| {
            let name = RouteStart::Wire(device.wire_name(wire));
            (name, Position::Wire(wire), None)
        };
        let (start, position, tie_off) = loop {
            let node = device.node(wire);
            let is_new = self.reached.insert(node);
            if let Some(&root) = self.net.roots.get(&node) {
                break match self.net.driver {
                    Driver::Constant(constant) => (
                        RouteStart::Constant(constant),
                        Position::Constant(constant),
                        Some(root),
                    ),
                    Driver::Pin { pin, .. } if is_new || !self.is_writable(wire) => {
                        (RouteStart::Pin(pin.clone()), Position::Wire(root), None)
                    }
                    Driver::Pin { .. } => at_wire(wire),
                };
            }
            let pip = self.drivers[&node];
            if !is_new {
                break at_wire(match self.is_writable(wire) {
                    true => wire,
                    false => device.endpoints(pip).1,
                });
            }
            pips.push(pip);
            (wire, _) = device.endpoints(pip);
        };
        pips.reverse();
        let track = Track {
            start: position,
            tie_off,
            pips,
            end: match sink {
                Some(_) => End::Pin(end),
                None => End::LastPip,
            },
        };
        self.text(start, &track, sink)
    }

    /// The names of the route that stands for `track` and ends at `sink`.
    fn text(&self, start: RouteStart, track: &Track, sink: Option<&Pin>) -> Route {
        let device = self.device;
        let mut tile = start.tile().map(str::to_owned);
        let step = |found| match found {
            FoundStep::Pin(_) => {
                let pin = sink.expect("only a sink ends a route at a pin");
                Step::Pin(pin.clone())
            }
            FoundStep::Through(pip) => through_step(device, pip),
            FoundStep::Wire(wire) => {
                let name = device.wire_name(wire);
                let is_new = tile.as_ref() != Some(&name.tile);
                if is_new {
                    tile = Some(name.tile.clone());
                }
                Step::Wire {
                    tile: is_new.then_some(name.tile),
                    wire: name.wire,
                }
            }
        };
        let steps = fewest_steps(device, track).into_iter().map(step);
        let hops = steps.map(|step| Hop {
            link: Link::Path,
            step,
        });
        Route {
            start,
            hops: hops.collect(),
        }
    }
}

/// The step for `pip`, which passes through a site.
pub(crate) fn through_step(device: &Device, pip: PipId) -> Step {
    let through =
        (device.path_through(pip)).expect("a through step has a PIP that passes through a site");
    Step::Through {
        site: through.site,
        entry: through.entry,
        exit: through.exit,
    }
}

/// Where a [`Track`] ends.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum End {
    LastPip,
    /// A pin on this wire.
    Pin(WireId),
    Wire(WireId),
}

/// The PIPs of a path in order.
pub(crate) struct Track {
    pub(crate) start: Position,
    /// The tie-off that a path from a constant uses.
    pub(crate) tie_off: Option<WireId>,
    pub(crate) pips: Vec<PipId>,
    pub(crate) end: End,
}

impl Track {
    /// The step that ends after the first `count` PIPs.
    fn step_after(&self, count: usize, device: &Device) -> FoundStep {
        let pip = self.pips[count - 1];
        match device.site_through(pip) {
            Some(_) => FoundStep::Through(pip),
            None => FoundStep::Wire(device.endpoints(pip).1),
        }
    }

    fn pin(&self) -> Option<FoundStep> {
        match self.end {
            End::Pin(wire) => Some(FoundStep::Pin(wire)),
            End::Wire(_) | End::LastPip => None,
        }
    }
}

/// The fewest steps, taken one after the other, that the reader turns into the PIPs of `track`.
/// Each PIP with bits or through a site has its own step.
pub(crate) fn fewest_steps(device: &Device, track: &Track) -> Vec<FoundStep> {
    let Track { pips, end, .. } = track;
    let pin = track.pin();
    let mut position = track.start;
    let (mut done, mut is_at_start) = (0, true);
    let mut steps = Vec::new();
    while done < pips.len() || pin.is_some() {
        let has_own_step = |&pip: &PipId| {
            device.kind(pip) == PipKind::Programmable || device.site_through(pip).is_some()
        };
        let own = pips[done..].iter().position(has_own_step);
        let farthest = own.map_or(pips.len(), |place| done + place + 1);
        let read = |step: FoundStep, count: usize| {
            let reached = read_step(device, position, step).ok()?;
            (reached.pips == pips[done..count]).then_some((step, count, reached.position))
        };
        let to_pin = pin.filter(|_| own.is_none());
        let found = to_pin.and_then(|pin| read(pin, pips.len())).or_else(|| {
            (done + 1..=farthest)
                .rev()
                .find_map(|count| read(track.step_after(count, device), count))
        });
        let Some((step, count, next)) = found else {
            let tie_off = track.tie_off.filter(|_| is_at_start);
            let source = || pips.get(done).map(|&pip| device.endpoints(pip).0);
            let wire = (tie_off.or_else(source))
                .filter(|&wire| position != Position::Wire(wire))
                .expect("the reader takes the PIP from the wire that the route named last");
            position = Position::Wire(wire);
            steps.push(FoundStep::Wire(wire));
            is_at_start = false;
            continue;
        };
        steps.push(step);
        (done, position, is_at_start) = (count, next, false);
        if matches!(step, FoundStep::Pin(_)) {
            break;
        }
    }
    if let End::Wire(wire) = *end
        && steps.last() != Some(&FoundStep::Wire(wire))
    {
        steps.push(FoundStep::Wire(wire));
    }
    steps
}
