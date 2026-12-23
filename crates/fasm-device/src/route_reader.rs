use crate::{Constant, Device, PipId, WireId};

/// Where a route is before its next step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Position {
    Wire(WireId),
    /// Any tie-off of the constant.
    Constant(Constant),
}

impl Position {
    /// Whether `wire` is on the node of the position.
    pub(crate) fn is_at(self, wire: WireId, device: &Device) -> bool {
        match self {
            Self::Wire(current) => device.node(current) == device.node(wire),
            Self::Constant(constant) => device.tie_off(wire) == Some(constant),
        }
    }
}

/// A step of a route.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum Hop {
    /// To a wire. A PIP in the tile of the wire drives it, or if no such PIP leads to it, a PIP
    /// in any tile of its node.
    Wire(WireId),
    /// To the pin on a wire. A PIP in any tile of its node can drive it.
    Pin(WireId),
    /// To the pin where a PIP through a site starts, and through that PIP.
    Through(PipId),
}

impl Hop {
    /// The wire where the route is after the step.
    pub(crate) fn exit(self, device: &Device) -> WireId {
        match self {
            Self::Wire(wire) | Self::Pin(wire) => wire,
            Self::Through(pip) => device.endpoints(pip).1,
        }
    }

    /// The wire where the path to the step ends.
    pub(crate) fn entry(self, device: &Device) -> WireId {
        match self {
            Self::Wire(wire) | Self::Pin(wire) => wire,
            Self::Through(pip) => device.endpoints(pip).0,
        }
    }
}

/// The PIPs that a step stands for, in order, and where the route is after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reached {
    pub(crate) pips: Vec<PipId>,
    pub(crate) position: Position,
}

/// Why a step stands for no PIPs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Blocked {
    /// None of the PIPs that drive the end of the step starts at the position.
    NoPip { drivers: Vec<PipId> },
    /// Each of these PIPs can end the step.
    SeveralPips(Vec<PipId>),
    /// The step needs this PIP, which only a step through a site may use.
    HiddenThrough(PipId),
}

/// Reads one step of a route from `from`. This is the only place that decides which PIPs a
/// step stands for, so a writer of routes asks it too.
pub(crate) fn read_step(device: &Device, from: Position, hop: Hop) -> Result<Reached, Blocked> {
    let (mut pips, end) = match hop {
        Hop::Wire(wire) => (arrive_at_wire(device, from, wire)?, wire),
        Hop::Pin(wire) => (arrive_at_node(device, from, wire)?, wire),
        Hop::Through(pip) => {
            let (entry, exit) = device.endpoints(pip);
            (arrive_at_node(device, from, entry)?, exit)
        }
    };
    if let Some(hidden) = hidden_through(device, &pips) {
        return Err(Blocked::HiddenThrough(hidden));
    }
    if let Hop::Through(pip) = hop {
        pips.push(pip);
    }
    Ok(Reached {
        pips,
        position: Position::Wire(end),
    })
}

/// The first of `pips` that passes through a site.
pub(crate) fn hidden_through(device: &Device, pips: &[PipId]) -> Option<PipId> {
    (pips.iter().copied()).find(|&pip| device.site_through(pip).is_some())
}

/// The PIPs without bits, in order, that must lead to `end` from the first wire that
/// `is_reached` accepts.
pub(crate) fn way_in(
    device: &Device,
    end: WireId,
    is_reached: impl Fn(WireId) -> bool,
) -> Option<Vec<PipId>> {
    let mut way = Vec::new();
    let mut wire = end;
    while !is_reached(wire) {
        let pip = device.only_way_in(device.node(wire))?;
        if way.contains(&pip) {
            return None;
        }
        way.push(pip);
        (wire, _) = device.endpoints(pip);
    }
    way.reverse();
    Some(way)
}

fn arrive_at_wire(device: &Device, from: Position, wire: WireId) -> Result<Vec<PipId>, Blocked> {
    match arrive(device, from, wire, device.pips_into(wire)) {
        Err(Blocked::NoPip { .. }) => arrive_at_node(device, from, wire),
        reached => reached,
    }
}

fn arrive_at_node(device: &Device, from: Position, wire: WireId) -> Result<Vec<PipId>, Blocked> {
    arrive(device, from, wire, device.uphill(device.node(wire)))
}

/// The PIPs from `from` to `end`, the last of them one of `drivers`.
fn arrive(
    device: &Device,
    from: Position,
    end: WireId,
    drivers: Vec<PipId>,
) -> Result<Vec<PipId>, Blocked> {
    if from.is_at(end, device) {
        return Ok(Vec::new());
    }
    let source = |pip| device.endpoints(pip).0;
    let direct: Vec<_> = (drivers.iter().copied())
        .filter(|&pip| from.is_at(source(pip), device))
        .collect();
    let from_same_wire = (direct.iter()).find(|&&pip| from == Position::Wire(source(pip)));
    match (from_same_wire, direct.as_slice()) {
        (Some(&pip), _) | (None, &[pip]) => return Ok(vec![pip]),
        _ => {}
    }
    let end_node = device.node(end);
    let ways: Vec<_> = (drivers.iter())
        .filter_map(|&pip| {
            let mut way = way_in(device, source(pip), |wire| from.is_at(wire, device))?;
            let loops = |&pip: &PipId| device.node(device.endpoints(pip).1) == end_node;
            if way.iter().any(loops) {
                return None;
            }
            way.push(pip);
            Some(way)
        })
        .collect();
    match <[_; 1]>::try_from(ways) {
        Ok([way]) => Ok(way),
        Err(ways) if ways.is_empty() => Err(Blocked::NoPip { drivers }),
        Err(ways) => {
            let ends = ways.iter().filter_map(|way| way.last().copied());
            Err(Blocked::SeveralPips(ends.collect()))
        }
    }
}
