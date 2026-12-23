use crate::fault::Faults;
use crate::{Device, DeviceError, Fault, NodeId, PipId, SiteId, TileId, WireId};
use fasm::{
    Design, FileId, Item, Prohibit, ProhibitKind, Reserve, ReserveKind, Span, Version, WireName,
};
use rustc_hash::{FxHashMap, FxHashSet};
use std::ops::RangeInclusive;

/// The kind of statement that keeps a part of the device free.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeper {
    Reserve,
    Prohibit,
}

impl Keeper {
    pub(crate) fn keyword(self) -> &'static str {
        match self {
            Self::Reserve => "reserve",
            Self::Prohibit => "prohibit",
        }
    }

    pub(crate) fn state(self) -> &'static str {
        match self {
            Self::Reserve => "reserved",
            Self::Prohibit => "prohibited",
        }
    }
}

/// A statement that keeps a part of the device free.
#[derive(Debug, Clone)]
pub(crate) struct Keep {
    pub(crate) keeper: Keeper,
    pub(crate) span: Option<Span>,
}

struct Region {
    columns: RangeInclusive<i32>,
    rows: RangeInclusive<i32>,
    /// Each wire that stays free, by the type of its tile and its place in it.
    except: FxHashSet<(u32, i32)>,
}

/// The nets and instances that a question about [`Reservations`] is for. A `prohibit` binds all
/// of them.
#[derive(Clone, Copy)]
pub(crate) enum Bound {
    /// Those of one file, which only the `reserve` statements of that file bind.
    File(FileId),
    /// Those of a copy, which no `reserve` binds.
    Copy,
    /// New ones, which every statement binds.
    New,
}

/// The parts of the device that the statements of a design keep free. The nets outside a copy
/// may use its `ports`, even if they are reserved.
#[derive(Default)]
pub(crate) struct Reservations {
    keeps: Vec<Keep>,
    sites: FxHashMap<SiteId, Vec<usize>>,
    nodes: FxHashMap<NodeId, Vec<usize>>,
    pips: FxHashMap<PipId, Vec<usize>>,
    regions: Vec<(usize, Region)>,
    ports: FxHashSet<NodeId>,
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
            except: FxHashSet::default(),
        })
    }

    /// Lets the wires called `name` stay free. Returns whether a tile has one.
    fn except(&mut self, name: &str, device: &Device) -> bool {
        let mut types = FxHashSet::default();
        let columns = &self.columns;
        let tiles = (self.rows.clone())
            .flat_map(|row| columns.clone().map(move |column| (column, row)))
            .filter_map(|(column, row)| device.tile_at(column, row))
            .filter(|&tile| types.insert(device.tile_type_id(tile)));
        let wires: Vec<_> = tiles
            .filter_map(|tile| Some((device.tile_type_id(tile), device.wire(tile, name).ok()?)))
            .map(|(tile_type, wire)| (tile_type, wire.index()))
            .collect();
        self.except.extend(&wires);
        !wires.is_empty()
    }

    fn has(&self, tile: TileId, device: &Device) -> bool {
        let (column, row) = device.grid_place(tile);
        self.columns.contains(&column) && self.rows.contains(&row)
    }

    /// The first of `wires` that does not stay free.
    fn wire(&self, wires: &[WireId], device: &Device) -> Option<WireId> {
        (wires.iter().copied()).find(|&wire| {
            let tile = device.tile_of(wire);
            self.has(tile, device)
                && !(self.except).contains(&(device.tile_type_id(tile), wire.index()))
        })
    }
}

impl Reservations {
    pub(crate) fn read(
        design: &Design,
        ports: &[WireId],
        device: &Device,
        faults: &mut Faults<'_>,
    ) -> Self {
        let mut read = Self::default();
        if design.version() == Version::V1 {
            return read;
        }
        for item in &design.items {
            match item {
                Item::Reserve(reserve) => read.reserve(reserve, device, faults),
                Item::Prohibit(Prohibit { kind, span }) => {
                    let added = read.prohibit(kind, span.as_ref(), device);
                    faults.reporting(span.as_ref(), added);
                }
                _ => {}
            }
        }
        if !read.is_empty() {
            read.ports = ports.iter().map(|&wire| device.node(wire)).collect();
        }
        read
    }

    fn keep(&mut self, keeper: Keeper, span: Option<&Span>) -> usize {
        self.keeps.push(Keep {
            keeper,
            span: span.cloned(),
        });
        self.keeps.len() - 1
    }

    fn reserve(&mut self, reserve: &Reserve, device: &Device, faults: &mut Faults<'_>) {
        let span = reserve.span.as_ref();
        let keep = self.keep(Keeper::Reserve, span);
        let added = match &reserve.kind {
            ReserveKind::Site(name) => self.keep_site(name, keep, device),
            ReserveKind::Wire(name) => self.keep_wire(name, keep, device),
            ReserveKind::Region { from, to, except } => {
                Region::between(from, to, device).map(|mut region| {
                    for name in except {
                        if !region.except(name, device) {
                            let fault = Fault::UnknownExceptWire {
                                wire: name.clone(),
                                from: from.clone(),
                                to: to.clone(),
                            };
                            faults.report(fault, span);
                        }
                    }
                    self.regions.push((keep, region));
                })
            }
        };
        faults.reporting(span, added);
    }

    fn prohibit(
        &mut self,
        kind: &ProhibitKind,
        span: Option<&Span>,
        device: &Device,
    ) -> Result<(), DeviceError> {
        let keep = self.keep(Keeper::Prohibit, span);
        match kind {
            ProhibitKind::Bel(name) => self.keep_site(name, keep, device),
            ProhibitKind::Wire(name) => self.keep_wire(name, keep, device),
            ProhibitKind::Pip(name) => {
                let tile = device.tile(&name.tile)?;
                let source = device.wire(tile, &name.source)?;
                let pip = device.pip(source, device.wire(tile, &name.destination)?)?;
                self.pips.entry(pip).or_default().push(keep);
                Ok(())
            }
            ProhibitKind::Region { from, to } => {
                let region = Region::between(from, to, device)?;
                self.regions.push((keep, region));
                Ok(())
            }
        }
    }

    fn keep_site(&mut self, name: &str, keep: usize, device: &Device) -> Result<(), DeviceError> {
        let site = device.site(name)?;
        self.sites.entry(site).or_default().push(keep);
        Ok(())
    }

    fn keep_wire(
        &mut self,
        name: &WireName,
        keep: usize,
        device: &Device,
    ) -> Result<(), DeviceError> {
        let wire = device.wire(device.tile(&name.tile)?, &name.wire)?;
        self.nodes.entry(device.node(wire)).or_default().push(keep);
        Ok(())
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.keeps.is_empty()
    }

    fn binds(&self, keep: usize, bound: Bound) -> bool {
        let Keep { keeper, span } = &self.keeps[keep];
        match (keeper, bound) {
            (Keeper::Prohibit, _) | (_, Bound::New) => true,
            (_, Bound::File(file)) => file_of(span.as_ref()) == file,
            (_, Bound::Copy) => false,
        }
    }

    /// The first statement of `keeps` that binds, if it comes before `other`.
    fn first(
        &self,
        keeps: Option<&Vec<usize>>,
        bound: Bound,
        other: Option<usize>,
    ) -> Option<usize> {
        let direct = keeps
            .into_iter()
            .flatten()
            .find(|&&keep| self.binds(keep, bound));
        direct
            .copied()
            .filter(|&keep| other.is_none_or(|other| keep < other))
    }

    fn regions(&self, bound: Bound) -> impl Iterator<Item = (usize, &Region)> {
        (self.regions.iter())
            .filter(move |(keep, _)| self.binds(*keep, bound))
            .map(|(keep, region)| (*keep, region))
    }

    /// The first statement that keeps `node` free, and the wire of `node` that it names.
    pub(crate) fn of_node(
        &self,
        node: NodeId,
        bound: Bound,
        device: &Device,
    ) -> Option<(&Keep, WireId)> {
        let bound = match self.ports.contains(&node) {
            true => Bound::Copy,
            false => bound,
        };
        let mut regions = self.regions(bound).peekable();
        let wires = match regions.peek() {
            Some(_) => device.wires(node),
            None => Vec::new(),
        };
        let in_region =
            regions.find_map(|(keep, region)| Some((keep, region.wire(&wires, device)?)));
        let other = in_region.map(|(keep, _)| keep);
        let direct = self.first(self.nodes.get(&node), bound, other);
        let (keep, wire) = direct.map(|keep| (keep, node.0)).or(in_region)?;
        Some((&self.keeps[keep], wire))
    }

    /// The first statement that keeps `site` free.
    pub(crate) fn of_site(&self, site: SiteId, bound: Bound, device: &Device) -> Option<&Keep> {
        let (tile, _) = device.site_place(site);
        let in_region = (self.regions(bound))
            .find(|(_, region)| region.has(tile, device))
            .map(|(keep, _)| keep);
        let direct = self.first(self.sites.get(&site), bound, in_region);
        Some(&self.keeps[direct.or(in_region)?])
    }

    /// The first statement that prohibits `pip` itself.
    pub(crate) fn of_pip(&self, pip: PipId) -> Option<&Keep> {
        let keeps = self.pips.get(&pip)?;
        Some(&self.keeps[*keeps.first()?])
    }
}

/// The file of a statement. One that is built in code is of the main file.
pub(crate) fn file_of(span: Option<&Span>) -> FileId {
    span.map(|span| span.file).unwrap_or_default()
}
