use crate::compile::check;
use crate::elaborate::{Alone, Library, Need};
use crate::relocation::Relocation;
use crate::{DesignError, Device, PinDirection, PipId, SiteId, TileId, WireId};
use fasm::{Design, Item, Version};
use indexmap::IndexSet;
use std::collections::{BTreeMap, HashMap};

/// A port of a macro, at the wire where a net outside joins it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortWire {
    pub name: String,
    pub wire: WireId,
    /// `Output` if the driver of the net is in the macro.
    pub direction: PinDirection,
}

/// What a macro uses of a device at one place, in the order of its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Footprint {
    /// The sites of its instances, then those that its PIPs pass through.
    pub sites: Vec<SiteId>,
    pub pips: Vec<PipId>,
    pub ports: Vec<PortWire>,
}

/// What a macro needs of one tile.
#[derive(Default)]
struct TileNeeds {
    needs: Vec<Need>,
    /// Whether a tile has them all, by its tile type.
    fits: HashMap<u32, bool>,
}

impl TileNeeds {
    fn fit(&mut self, tile: TileId, relocation: Relocation, device: &Device) -> bool {
        let Ok(moved) = relocation.tile(tile, device) else {
            return false;
        };
        let needs = &self.needs;
        *(self.fits.entry(device.tile_type_id(moved)))
            .or_insert_with(|| needs.iter().all(|need| need.fits(relocation, device)))
    }
}

impl Need {
    fn tile(&self, device: &Device) -> TileId {
        match self {
            Self::Site(site) | Self::Pin { site, .. } => device.site_place(*site).0,
            Self::Wire(wire) => device.tile_of(*wire),
        }
    }

    fn fits(&self, relocation: Relocation, device: &Device) -> bool {
        match self {
            Self::Site(site) => relocation.site(*site, device).is_ok(),
            Self::Wire(wire) => relocation.wire(*wire, device).is_ok(),
            Self::Pin { site, name } => {
                (relocation.site(*site, device)).is_ok_and(|moved| device.pin(moved, name).is_ok())
            }
        }
    }
}

/// The sites where the macro `name` can be placed, sorted. Everything that its text states
/// holds when its anchor is at one of them, but a gap or an open chain may have no path.
///
/// Fails if the macro has a fault where it is written.
pub fn anchors(name: &str, design: &Design, device: &Device) -> Result<Vec<SiteId>, DesignError> {
    let library = Library::read(design, device)?;
    let source = library.get(name)?;
    let written = library.write(source, None)?;
    check(&written.parts, device, Version::V2, drop)?;
    let mut by_tile: BTreeMap<TileId, TileNeeds> = BTreeMap::new();
    for need in written.needs {
        let tile = by_tile.entry(need.tile(device)).or_default();
        tile.needs.push(need);
    }
    let mut has_names = |site| {
        Relocation::between(written.anchor, site, device).is_ok_and(|relocation| {
            (by_tile.iter_mut()).all(|(&tile, needs)| needs.fit(tile, relocation, device))
        })
    };
    let holds = |site| {
        let copy = library.write(source, Some(site));
        copy.is_ok_and(|copy| check(&copy.parts, device, Version::V2, drop).is_ok())
    };
    let (_, index) = device.site_place(written.anchor);
    Ok((device.tiles())
        .filter_map(|tile| device.site_in(tile, index))
        .filter(|&site| has_names(site) && holds(site))
        .collect())
}

/// What the macro `name` uses of `device` when its anchor is at `anchor`.
///
/// Fails with every fault that [`compile`](crate::compile) finds in such a copy, except for
/// an input port that no net reaches.
pub fn footprint(
    name: &str,
    anchor: SiteId,
    design: &Design,
    device: &Device,
) -> Result<Footprint, DesignError> {
    let library = Library::read(design, device)?;
    let Alone { parts, ports, .. } = library.write(library.get(name)?, Some(anchor))?;
    let elaborated = parts.closed()?;
    let checked = check(&elaborated, device, Version::V2, drop)?.closed()?;
    let pips: Vec<_> = (checked.nets.iter())
        .flat_map(|net| net.arcs.iter().map(|arc| arc.pip.part))
        .collect();
    let instances = (elaborated.design.items.iter()).filter_map(|item| match item {
        Item::Instance(instance) => checked.placement.site(&instance.name),
        _ => None,
    });
    let through = pips.iter().filter_map(|&pip| device.site_through(pip));
    let sites: IndexSet<_> = instances.chain(through).collect();
    Ok(Footprint {
        sites: sites.into_iter().collect(),
        pips,
        ports,
    })
}
