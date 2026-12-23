use crate::fault::Faults;
use crate::{Device, DeviceError, NodeId, PipId, SiteId, TileId, WireId};
use fasm::{Design, Item, Prohibit, ProhibitKind, Span, Version};
use rustc_hash::FxHashMap;
use std::ops::RangeInclusive;

/// A statement that keeps a part of the device free.
#[derive(Debug)]
pub(crate) struct Prohibition {
    pub(crate) span: Option<Span>,
}

struct Region {
    columns: RangeInclusive<i32>,
    rows: RangeInclusive<i32>,
}

/// The parts of the device that the statements of a design keep free. Each part has the place of
/// its first statement in `statements`.
#[derive(Default)]
pub(crate) struct Prohibited {
    statements: Vec<Prohibition>,
    sites: FxHashMap<SiteId, usize>,
    nodes: FxHashMap<NodeId, usize>,
    pips: FxHashMap<PipId, usize>,
    regions: Vec<(usize, Region)>,
}

fn between(one: i32, other: i32) -> RangeInclusive<i32> {
    one.min(other)..=one.max(other)
}

impl Region {
    fn between(from: &str, to: &str, device: &Device) -> Result<Self, DeviceError> {
        let [(column, row), (last_column, last_row)] =
            [device.tile(from)?, device.tile(to)?].map(|tile| device.grid_place(tile));
        Ok(Self {
            columns: between(column, last_column),
            rows: between(row, last_row),
        })
    }

    fn has(&self, tile: TileId, device: &Device) -> bool {
        let (column, row) = device.grid_place(tile);
        self.columns.contains(&column) && self.rows.contains(&row)
    }
}

/// The one of two statements that comes first.
fn first<T>(one: Option<(usize, T)>, other: Option<(usize, T)>) -> Option<(usize, T)> {
    (one.into_iter().chain(other)).min_by_key(|(statement, _)| *statement)
}

impl Prohibited {
    pub(crate) fn read(design: &Design, device: &Device, faults: &mut Faults<'_>) -> Self {
        let mut read = Self::default();
        if design.version() == Version::V1 {
            return read;
        }
        for item in &design.items {
            if let Item::Prohibit(Prohibit { kind, span }) = item {
                let added = read.add(kind, span.as_ref(), device);
                faults.reporting(span.as_ref(), added);
            }
        }
        read
    }

    fn add(
        &mut self,
        kind: &ProhibitKind,
        span: Option<&Span>,
        device: &Device,
    ) -> Result<(), DeviceError> {
        let statement = self.statements.len();
        match kind {
            ProhibitKind::Bel(name) => {
                self.sites.entry(device.site(name)?).or_insert(statement);
            }
            ProhibitKind::Wire(name) => {
                let wire = device.wire(device.tile(&name.tile)?, &name.wire)?;
                self.nodes.entry(device.node(wire)).or_insert(statement);
            }
            ProhibitKind::Pip(name) => {
                self.pips.entry(device.find_pip(name)?).or_insert(statement);
            }
            ProhibitKind::Region { from, to } => {
                (self.regions).push((statement, Region::between(from, to, device)?));
            }
        }
        self.statements.push(Prohibition {
            span: span.cloned(),
        });
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.statements.is_empty()
    }

    /// The first statement that keeps `node` free, and the wire of `node` that it names.
    pub(crate) fn of_node(&self, node: NodeId, device: &Device) -> Option<(&Prohibition, WireId)> {
        let direct = self.nodes.get(&node).map(|&statement| (statement, node.0));
        let in_region = || {
            let wires = device.wires(node);
            self.regions.iter().find_map(|(statement, region)| {
                let mut wires = wires.iter().copied();
                let wire = wires.find(|&wire| region.has(device.tile_of(wire), device))?;
                Some((*statement, wire))
            })
        };
        let in_region = (!self.regions.is_empty()).then(in_region).flatten();
        let (statement, wire) = first(direct, in_region)?;
        Some((&self.statements[statement], wire))
    }

    /// The first statement that keeps `site` free.
    pub(crate) fn of_site(&self, site: SiteId, device: &Device) -> Option<&Prohibition> {
        let direct = self.sites.get(&site).map(|&statement| (statement, ()));
        let tile = device.site_tile(site);
        let in_region = (self.regions.iter())
            .find(|(_, region)| region.has(tile, device))
            .map(|(statement, _)| (*statement, ()));
        let (statement, ()) = first(direct, in_region)?;
        Some(&self.statements[statement])
    }

    /// The first statement that prohibits `pip` itself.
    pub(crate) fn of_pip(&self, pip: PipId) -> Option<&Prohibition> {
        self.pips.get(&pip).map(|&place| &self.statements[place])
    }
}
