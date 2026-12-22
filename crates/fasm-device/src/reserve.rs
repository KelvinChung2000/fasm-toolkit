use crate::fault::Faults;
use crate::{Device, DeviceError, Fault, NodeId, SiteId, TileId, WireId};
use fasm::{Design, FileId, Item, Reserve, ReserveKind, Span, Version};
use rustc_hash::FxHashSet;
use std::ops::RangeInclusive;

/// What a `reserve` statement keeps free.
struct Area {
    extent: Extent,
    span: Option<Span>,
}

enum Extent {
    Site(SiteId),
    Node(NodeId),
    Region {
        columns: RangeInclusive<i32>,
        rows: RangeInclusive<i32>,
        /// Each wire that stays free, by the type of its tile and its place in it.
        except: FxHashSet<(u32, i32)>,
    },
}

/// The nets and instances that a question about [`Reservations`] is for.
#[derive(Clone, Copy)]
pub(crate) enum Bound {
    /// Those of one file, which only the statements of that file bind.
    File(FileId),
    /// New ones, which every statement binds.
    New,
}

/// The parts of the device that the `reserve` statements of a design keep free. The nets
/// outside a copy may use its `ports`.
#[derive(Default)]
pub(crate) struct Reservations {
    areas: Vec<Area>,
    ports: FxHashSet<NodeId>,
}

fn is_in_region(extent: &Extent, tile: TileId, device: &Device) -> bool {
    let Extent::Region { columns, rows, .. } = extent else {
        return false;
    };
    let (column, row) = device.grid_place(tile);
    columns.contains(&column) && rows.contains(&row)
}

fn between(one: i32, other: i32) -> RangeInclusive<i32> {
    one.min(other)..=one.max(other)
}

impl Extent {
    fn of(reserve: &Reserve, device: &Device, faults: &mut Faults<'_>) -> Option<Self> {
        let span = reserve.span.as_ref();
        match &reserve.kind {
            ReserveKind::Site(name) => {
                let site = device.site(name).map(Self::Site);
                faults.reporting(span, site)
            }
            ReserveKind::Wire(name) => {
                let wire = (device.tile(&name.tile)).and_then(|tile| device.wire(tile, &name.wire));
                faults.reporting(span, wire.map(|wire| Self::Node(device.node(wire))))
            }
            ReserveKind::Region { from, to, except } => {
                let corners = device
                    .tile(from)
                    .and_then(|from| Ok::<_, DeviceError>([from, device.tile(to)?]));
                let corners = faults.reporting(span, corners)?;
                let [(column, row), (last_column, last_row)] =
                    corners.map(|tile| device.grid_place(tile));
                let (columns, rows) = (between(column, last_column), between(row, last_row));
                let mut types = FxHashSet::default();
                let tiles: Vec<_> = (rows.clone())
                    .flat_map(|row| columns.clone().map(move |column| (column, row)))
                    .filter_map(|(column, row)| device.tile_at(column, row))
                    .filter(|&tile| types.insert(device.tile_type_id(tile)))
                    .collect();
                let mut free = FxHashSet::default();
                for name in except {
                    let wires = tiles.iter().filter_map(|&tile| {
                        let wire = device.wire(tile, name).ok()?;
                        Some((device.tile_type_id(tile), wire.index()))
                    });
                    let wires: Vec<_> = wires.collect();
                    if wires.is_empty() {
                        let fault = Fault::UnknownExceptWire {
                            wire: name.clone(),
                            from: from.clone(),
                            to: to.clone(),
                        };
                        faults.report(fault, span);
                    }
                    free.extend(wires);
                }
                Some(Self::Region {
                    columns,
                    rows,
                    except: free,
                })
            }
        }
    }

    /// The wire of `node` that is reserved, if there is one.
    fn wire(&self, node: NodeId, device: &Device) -> Option<WireId> {
        match self {
            Self::Site(_) => None,
            Self::Node(reserved) => (*reserved == node).then_some(node.0),
            Self::Region { except, .. } => device.wires(node).into_iter().find(|&wire| {
                let tile = device.tile_of(wire);
                is_in_region(self, tile, device)
                    && !except.contains(&(device.tile_type_id(tile), wire.index()))
            }),
        }
    }

    fn has_site(&self, site: SiteId, device: &Device) -> bool {
        match self {
            Self::Site(reserved) => *reserved == site,
            Self::Node(_) => false,
            Self::Region { .. } => is_in_region(self, device.site_place(site).0, device),
        }
    }
}

impl Reservations {
    pub(crate) fn read(
        design: &Design,
        ports: &[WireId],
        device: &Device,
        faults: &mut Faults<'_>,
    ) -> Self {
        if design.version() == Version::V1 {
            return Self::default();
        }
        let reserves = design.items.iter().filter_map(|item| match item {
            Item::Reserve(reserve) => Some(reserve),
            _ => None,
        });
        let areas = reserves.filter_map(|reserve| {
            Some(Area {
                extent: Extent::of(reserve, device, faults)?,
                span: reserve.span.clone(),
            })
        });
        let areas: Vec<_> = areas.collect();
        Self {
            ports: match areas.is_empty() {
                true => FxHashSet::default(),
                false => ports.iter().map(|&wire| device.node(wire)).collect(),
            },
            areas,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.areas.is_empty()
    }

    fn binding(&self, bound: Bound) -> impl Iterator<Item = &Area> {
        self.areas.iter().filter(move |area| match bound {
            Bound::File(file) => file_of(area.span.as_ref()) == file,
            Bound::New => true,
        })
    }

    /// The first statement that keeps `node` free, and the wire of `node` that it names.
    pub(crate) fn of_node(
        &self,
        node: NodeId,
        bound: Bound,
        device: &Device,
    ) -> Option<(Option<&Span>, WireId)> {
        if self.ports.contains(&node) {
            return None;
        }
        self.binding(bound)
            .find_map(|area| Some((area.span.as_ref(), area.extent.wire(node, device)?)))
    }

    /// The first statement that keeps `site` free.
    pub(crate) fn of_site(
        &self,
        site: SiteId,
        bound: Bound,
        device: &Device,
    ) -> Option<Option<&Span>> {
        self.binding(bound)
            .find(|area| area.extent.has_site(site, device))
            .map(|area| area.span.as_ref())
    }
}

/// The file of a statement. One that is built in code is of the main file.
pub(crate) fn file_of(span: Option<&Span>) -> FileId {
    span.map(|span| span.file).unwrap_or_default()
}
