use crate::compile::{Checked, check};
use crate::evaluate::{NamedEnd, PlacedMacro, with_macro};
use crate::{
    DesignError, Device, Fault, NodeId, PinDirection, PipId, ProgramFault, SiteId, WireId,
};
use fasm::Version;
use fasm::language::{Expression, LoadedProgram};
use indexmap::{IndexMap, IndexSet};
use std::collections::HashSet;
use std::path::PathBuf;

/// A name of a macro for a pin or a wire that a net outside can join.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortWire {
    pub name: String,
    pub wire: WireId,
    /// `Output` if the driver of the net is in the macro.
    pub direction: PinDirection,
}

/// What a macro uses of a device at one Bel, in the order of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Footprint {
    /// The sites of its cells, then those that its PIPs pass through.
    pub sites: Vec<SiteId>,
    pub pips: Vec<PipId>,
    pub ports: Vec<PortWire>,
}

/// The names of `placed` that a net outside can join. An input that a net of the macro has as
/// a sink is not one of them.
pub(crate) fn ports<'p>(
    placed: &'p PlacedMacro,
    checked: &Checked<'_>,
    device: &Device,
) -> Vec<(&'p NamedEnd, PinDirection)> {
    let sinks = (checked.nets.iter()).flat_map(|net| &net.sinks);
    let sinks: HashSet<NodeId> = sinks
        .filter_map(|sink| checked.placement.pin(sink.part, device).ok())
        .map(|wire| device.node(wire))
        .collect();
    let ports = placed.ends.iter().filter_map(|end| {
        let node = device.node(end.wire);
        let is_driven = checked.occupancy.drivers.contains_key(&node) || sinks.contains(&node);
        let has_output = || {
            let mut pins = device.pins(node).into_iter();
            pins.any(|pin| pin.direction == PinDirection::Output)
        };
        let direction = match (end.pin, is_driven) {
            (Some(PinDirection::Input), true) => return None,
            (Some(direction), _) => direction,
            (None, true) => PinDirection::Output,
            (None, false) if has_output() => PinDirection::Output,
            (None, false) => PinDirection::Input,
        };
        Some((end, direction))
    });
    ports.collect()
}

fn checked<'a>(placed: &'a PlacedMacro, device: &'a Device) -> Result<Checked<'a>, DesignError> {
    check(&placed.design, device, Version::V2, drop)
}

/// The Bels with the same first fault.
struct Misfit {
    first: SiteId,
    count: usize,
    error: DesignError,
}

/// The kind and the place of a fault.
type FaultKey = (&'static str, Option<PathBuf>, Option<u32>);

/// Reads the first `most` places where a macro has no fault. A gap is no fault.
///
/// Fails if there is no such place, with the faults that the most Bels have. A Bel of a wrong
/// type counts only if there are no others.
pub(crate) fn places<T: Send>(
    program: &LoadedProgram,
    expression: &Expression,
    device: &Device,
    most: usize,
    read: impl Fn(SiteId, &PlacedMacro, &Checked<'_>) -> T + Sync,
) -> Result<Vec<T>, DesignError> {
    with_macro(program, expression, device, |source| {
        let mut found = Vec::new();
        let mut misfits: IndexMap<FaultKey, Misfit> = IndexMap::new();
        for bel in device.sites() {
            if found.len() == most {
                break;
            }
            if !source.takes(bel) {
                continue;
            }
            let result = source.at(bel).and_then(|placed| {
                let checked = checked(&placed, device)?;
                Ok(read(bel, &placed, &checked))
            });
            match result {
                Ok(value) => found.push(value),
                Err(error) => {
                    let first = &error.diagnostics[0];
                    let file = first.location.as_ref().and_then(|place| place.file.clone());
                    let key = (first.fault.code(), file, first.line());
                    let misfit = misfits.entry(key).or_insert_with(|| Misfit {
                        first: bel,
                        count: 0,
                        error,
                    });
                    misfit.count += 1;
                }
            }
        }
        if !found.is_empty() {
            return Ok(found);
        }
        let expression = expression.to_string();
        let common = (misfits.into_values().rev()).max_by_key(|misfit| {
            let first = &misfit.error.diagnostics[0].fault;
            let is_wrong_type = matches!(first, Fault::Program(ProgramFault::WrongType { .. }));
            (!is_wrong_type, misfit.count)
        });
        let Some(Misfit { first, error, .. }) = common else {
            return Err(Fault::NoBelOfType { expression }.into());
        };
        let bel = device.site_name(first).to_owned();
        let mut faults = DesignError::from(Fault::NoAnchor { expression, bel });
        faults.diagnostics.extend(error.diagnostics);
        Err(faults)
    })?
}

/// The Bels where the macro that `expression` names, such as `column<stage, 4>`, has no fault,
/// sorted. A gap does not leave a Bel out.
///
/// The macro is alone: the cells, the nets and the `prohibit` calls of its file do not count.
///
/// Fails with the faults of the program, or if the macro fits at no Bel.
pub fn anchors(
    program: &LoadedProgram,
    expression: &Expression,
    device: &Device,
) -> Result<Vec<SiteId>, DesignError> {
    places(program, expression, device, usize::MAX, |bel, _, _| bel)
}

/// What the macro that `expression` names uses of `device` at `bel`.
///
/// Fails with every fault that [`compile`](crate::compile) finds in the macro there, a gap
/// included.
pub fn footprint(
    program: &LoadedProgram,
    expression: &Expression,
    bel: SiteId,
    device: &Device,
) -> Result<Footprint, DesignError> {
    let placed = with_macro(program, expression, device, |source| source.at(bel))??;
    let checked = checked(&placed, device)?.closed()?;
    let pips: Vec<_> = (checked.nets.iter())
        .flat_map(|net| net.pips.iter().map(|routed| routed.pip.part))
        .collect();
    let cells = (placed.design.items.iter()).filter_map(|item| match item {
        fasm::Item::Instance(instance) => checked.placement.site(&instance.name),
        _ => None,
    });
    let through = pips.iter().filter_map(|&pip| device.site_through(pip));
    let sites: IndexSet<_> = cells.chain(through).collect();
    let ports = ports(&placed, &checked, device).into_iter();
    Ok(Footprint {
        sites: sites.into_iter().collect(),
        ports: ports
            .map(|(end, direction)| PortWire {
                name: end.name.clone(),
                wire: end.wire,
                direction,
            })
            .collect(),
        pips,
    })
}
