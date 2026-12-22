use crate::compile::RoutedNet;
use crate::flat::Driver;
use crate::route_reader::{Hop, Position, read_step};
use crate::{Constant, Device, NodeId, PipId, PipKind, WireId};
use fasm::{Link, Pin, Route, RouteStart, Step, is_name};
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

    /// Whether FASM++ can write the name of `wire`. A device checks only the wires of PIPs.
    fn is_writable(&self, wire: WireId) -> bool {
        is_name(&self.device.wire_name(wire).wire)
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
                    Driver::Pin { pin, .. } if is_new || !self.is_writable(wire) => {
                        Start::Driver { pin, wire: root }
                    }
                    Driver::Pin { .. } | Driver::Port { .. } => Start::Wire(wire),
                };
            }
            let pip = self.drivers[&node];
            if !is_new {
                break Start::Wire(match self.is_writable(wire) {
                    true => wire,
                    false => self.device.endpoints(pip).1,
                });
            }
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
        let device = self.device;
        let mut tile = None;
        let (start, position, tie_off) = match *start {
            Start::Driver { pin, wire } => {
                (RouteStart::Pin(pin.clone()), Position::Wire(wire), None)
            }
            Start::Constant { constant, wire } => (
                RouteStart::Constant(constant),
                Position::Constant(constant),
                Some(wire),
            ),
            Start::Wire(wire) => {
                let name = device.wire_name(wire);
                tile = Some(name.tile.clone());
                (RouteStart::Wire(name), Position::Wire(wire), None)
            }
        };
        let track = Track {
            start: position,
            tie_off,
            pips: pips.to_vec(),
            end: sink.map_or(End::LastPip, |(_, wire)| End::Pin(wire)),
        };
        let step = |hop| match hop {
            Hop::Pin(_) => {
                let (pin, _) = sink.expect("only a sink ends a route at a pin");
                Step::Pin(pin.clone())
            }
            Hop::Through(pip) => through_step(device, pip),
            Hop::Wire(wire) => {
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
        let steps = hops(device, &[track]).into_iter().map(step);
        let hops = steps.map(|step| fasm::Hop {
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

/// The PIPs of a path in order, at one place of the device.
pub(crate) struct Track {
    pub(crate) start: Position,
    /// The tie-off that a path from a constant uses.
    pub(crate) tie_off: Option<WireId>,
    pub(crate) pips: Vec<PipId>,
    pub(crate) end: End,
}

impl Track {
    /// The step that ends after the first `count` PIPs.
    fn hop_after(&self, count: usize, device: &Device) -> Hop {
        let pip = self.pips[count - 1];
        match device.site_through(pip) {
            Some(_) => Hop::Through(pip),
            None => Hop::Wire(device.endpoints(pip).1),
        }
    }

    fn pin(&self) -> Option<Hop> {
        match self.end {
            End::Pin(wire) => Some(Hop::Pin(wire)),
            End::Wire(_) | End::LastPip => None,
        }
    }
}

/// The fewest steps, taken one after the other, that the reader turns into the PIPs of the
/// first of `tracks`. The others are the same path elsewhere, and the same steps give their
/// PIPs. Each PIP with bits or through a site has its own step.
pub(crate) fn hops(device: &Device, tracks: &[Track]) -> Vec<Hop> {
    let first = &tracks[0];
    let mut positions: Vec<_> = tracks.iter().map(|track| track.start).collect();
    let (mut done, mut is_at_start) = (0, true);
    let mut hops = Vec::new();
    while done < first.pips.len() || first.pin().is_some() {
        let has_own_step = |&pip: &PipId| {
            device.kind(pip) == PipKind::Programmable || device.site_through(pip).is_some()
        };
        let own = first.pips[done..].iter().position(has_own_step);
        let farthest = own.map_or(first.pips.len(), |place| done + place + 1);
        let last = own.is_none().then(|| first.pin()).flatten();
        let read = |hop_of: &dyn Fn(&Track) -> Hop, count: usize| {
            let reach = |(track, &position): (&Track, &Position)| {
                let reached = read_step(device, position, hop_of(track)).ok()?;
                (reached.pips == track.pips[done..count]).then_some(reached.position)
            };
            (tracks.iter().zip(&positions).map(reach)).collect::<Option<Vec<_>>>()
        };
        let to_pin = last.and_then(|hop| {
            let pin = |track: &Track| track.pin().expect("every track of a path ends alike");
            Some((hop, first.pips.len(), read(&pin, first.pips.len())?))
        });
        let found = to_pin.or_else(|| {
            (done + 1..=farthest).rev().find_map(|count| {
                let next = read(&|track| track.hop_after(count, device), count)?;
                Some((first.hop_after(count, device), count, next))
            })
        });
        let Some((hop, count, next)) = found else {
            let source = |track: &Track| {
                let tie_off = track.tie_off.filter(|_| is_at_start);
                let source = || track.pips.get(done).map(|&pip| device.endpoints(pip).0);
                tie_off.or_else(source).map(Position::Wire)
            };
            let named: Option<Vec<_>> = tracks.iter().map(source).collect();
            positions = (named.filter(|named| *named != positions))
                .expect("the reader takes the PIP from the wire that the route named last");
            let Position::Wire(wire) = positions[0] else {
                unreachable!("only the start of a track is a constant")
            };
            hops.push(Hop::Wire(wire));
            is_at_start = false;
            continue;
        };
        hops.push(hop);
        (done, positions, is_at_start) = (count, next, false);
        if matches!(hop, Hop::Pin(_)) {
            break;
        }
    }
    if let End::Wire(wire) = first.end
        && hops.last() != Some(&Hop::Wire(wire))
    {
        hops.push(Hop::Wire(wire));
    }
    hops
}
