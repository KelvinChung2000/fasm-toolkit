use crate::flat::{Placement, read_hop};
use crate::layout::Layout;
use crate::route_reader::{Hop, Position, read_step};
use crate::route_writer::through_step;
use crate::{Device, PinDirection, PipId, PipKind, SiteId, WireId};
use fasm::{Instance, Pin, Route, RouteStart, Step};
use indexmap::IndexSet;
use std::collections::{HashMap, HashSet};

/// A step that can follow a route, and the PIPs that it stands for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NextStep {
    pub step: Step,
    pub pips: Vec<PipId>,
}

/// The instances that see each other, each at its site, and the routes between their pins. A
/// route through a port of a copy has no answer from that port on.
pub struct Routing<'a> {
    device: &'a Device,
    layout: Layout,
    placement: Placement<'a>,
    instances: HashMap<SiteId, &'a str>,
}

/// Where a route is, and the tile of its last wire.
struct Place<'r> {
    position: Position,
    tile: Option<&'r str>,
}

impl<'a> Routing<'a> {
    /// Each instance has the prefix of its file before it. A fault leaves out its instance.
    pub fn new(
        device: &'a Device,
        instances: impl IntoIterator<Item = (&'a str, &'a Instance)>,
    ) -> Self {
        let mut routing = Self {
            device,
            layout: Layout::default(),
            placement: Placement::default(),
            instances: HashMap::new(),
        };
        for (prefix, instance) in instances {
            let sites = routing.layout.add(instance, prefix, device);
            if let ([Some(site)], true) = (&*sites, device.has_site_type(&instance.kind)) {
                routing.placement.add(instance, *site);
                routing.instances.insert(*site, &instance.name);
            }
        }
        routing
    }

    /// The site of the instance or the copy `name`.
    pub fn site_of(&self, name: &str) -> Option<SiteId> {
        self.layout.site_of(name)
    }

    /// The site of one more instance at `place`, unless it is an array or a fault.
    pub fn site_at(&self, place: &fasm::Place) -> Option<SiteId> {
        match &*self.layout.sites(place, "", self.device) {
            [Some(site)] => Some(*site),
            _ => None,
        }
    }

    fn start<'r>(&self, start: &'r RouteStart) -> Option<Place<'r>> {
        let (position, tile) = match start {
            RouteStart::Pin(pin) => {
                let wire = self.placement.pin(pin, self.device).ok()?;
                (Position::Wire(wire), None)
            }
            RouteStart::Wire(name) => {
                let tile = self.device.tile(&name.tile).ok()?;
                let wire = self.device.wire(tile, &name.wire).ok()?;
                (Position::Wire(wire), Some(name.tile.as_str()))
            }
            RouteStart::Constant(constant) => (Position::Constant(*constant), None),
        };
        Some(Place { position, tile })
    }

    /// Takes `hop` from `place`. Returns its PIPs, or `None` if it is a fault.
    fn take<'r>(&self, place: &mut Place<'r>, hop: &'r fasm::Hop) -> Option<Vec<PipId>> {
        if matches!(hop.step, Step::Ends(_)) {
            return None;
        }
        let end = read_hop(self.device, &self.placement, &hop.step, &mut place.tile).ok()?;
        if hop.link == fasm::Link::Gap {
            place.position = Position::Wire(end.entry(self.device));
        }
        let reached = read_step(self.device, place.position, end).ok()?;
        place.position = reached.position;
        Some(reached.pips)
    }

    /// The PIPs that the hop at `index` of `route` stands for, or `None` if it or a hop before
    /// it is a fault.
    pub fn pips(&self, route: &Route, index: usize) -> Option<Vec<PipId>> {
        let mut place = self.start(&route.start)?;
        for hop in &route.hops[..index] {
            self.take(&mut place, hop)?;
        }
        self.take(&mut place, &route.hops[index])
    }

    /// The steps that can follow `start` and `hops`: wires, paths through a site, and input pins
    /// of the instances. Each stands for the PIPs that must be there and at most one more. There
    /// are none if a hop is a fault, or right after a constant.
    pub fn next_steps(&self, start: &RouteStart, hops: &[fasm::Hop]) -> Vec<NextStep> {
        let Some(mut place) = self.start(start) else {
            return Vec::new();
        };
        for hop in hops {
            if self.take(&mut place, hop).is_none() {
                return Vec::new();
            }
        }
        let Position::Wire(from) = place.position else {
            return Vec::new();
        };
        let device = self.device;
        let mut nodes = IndexSet::from([device.node(from)]);
        let mut implied = nodes.clone();
        let mut read = 0;
        let mut found = Vec::new();
        let mut known = HashSet::new();
        let mut add = |hop, step: &dyn Fn() -> Step| {
            if let Ok(reached) = read_step(device, place.position, hop)
                && known.insert(hop)
            {
                let (step, pips) = (step(), reached.pips);
                found.push(NextStep { step, pips });
            }
        };
        while let Some(&node) = implied.get_index(read) {
            read += 1;
            for pip in device.downhill(node) {
                if device.kind(pip) == PipKind::Undocumented {
                    continue;
                }
                if device.site_through(pip).is_some() {
                    add(Hop::Through(pip), &|| through_step(device, pip));
                    continue;
                }
                let (_, wire) = device.endpoints(pip);
                add(Hop::Wire(wire), &|| self.wire_step(wire, place.tile));
                let next = device.node(wire);
                nodes.insert(next);
                if device.only_way_in(next) == Some(pip) {
                    implied.insert(next);
                }
            }
        }
        for pin in nodes.into_iter().flat_map(|node| device.pins(node)) {
            if pin.direction == PinDirection::Input
                && let Some(&instance) = self.instances.get(&pin.site)
            {
                let wire = (device.pin(pin.site, &pin.name)).expect("the device gave the pin");
                let instance = instance.to_owned();
                let name = pin.name;
                let step = Step::Pin(Pin { instance, name });
                add(Hop::Pin(wire), &|| step.clone());
            }
        }
        found
    }

    fn wire_step(&self, wire: WireId, last_tile: Option<&str>) -> Step {
        let name = self.device.wire_name(wire);
        Step::Wire {
            tile: Some(name.tile).filter(|tile| last_tile != Some(tile)),
            wire: name.wire,
        }
    }
}
