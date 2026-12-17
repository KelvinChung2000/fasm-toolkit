use crate::database::{
    DeviceJson, LoadError, PartJson, TileConnectionJson, TileJson, TileTypeJson, read_json,
    read_yaml,
};
use crate::series7::{CLOCK_TILE_PREFIXES, route_through, site_scope};
use crate::tile_type::{Alias, Arc, LocalSite, TileKind, TileType};
use fasm_device::{
    Constant, DeviceError, PipKind, PipName, Routing, SetFeature, SiteFeature, SitePin, Sites,
    Target, Unsupported,
};
use indexmap::IndexMap;
use std::collections::{BTreeSet, HashMap};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileId(u32);

/// A wire of a tile. IDs sort by tile, then by the wire's place in its tile type.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct WireId {
    tile: u32,
    index: u32,
}

/// One direction of a PIP of a tile. IDs sort as [`WireId`] does.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PipId {
    tile: u32,
    index: u32,
}

/// A node, named by its lowest wire.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(WireId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SiteId(u32);

macro_rules! packed_in_u64 {
    ($($id:ident),*) => {$(
        impl From<$id> for u64 {
            fn from(id: $id) -> u64 {
                (u64::from(id.tile) << 32) | u64::from(id.index)
            }
        }

        impl From<u64> for $id {
            fn from(bits: u64) -> Self {
                Self {
                    tile: (bits >> 32) as u32,
                    index: bits as u32,
                }
            }
        }
    )*};
}

packed_in_u64!(WireId, PipId);

impl From<NodeId> for u64 {
    fn from(node: NodeId) -> u64 {
        node.0.into()
    }
}

impl From<u64> for NodeId {
    fn from(bits: u64) -> Self {
        Self(bits.into())
    }
}

macro_rules! numbered {
    ($($id:ident),*) => {$(
        impl From<$id> for u32 {
            fn from(id: $id) -> u32 {
                id.0
            }
        }

        impl From<u32> for $id {
            fn from(number: u32) -> Self {
                Self(number)
            }
        }
    )*};
}

numbered!(TileId, SiteId);

/// A wire of the tile at an offset that joins the same node.
struct Link {
    dx: i64,
    dy: i64,
    tile_type: usize,
    wire: u32,
}

struct Site {
    name: String,
    site_type: String,
    tile: u32,
    local: Option<usize>,
    x: i64,
    y: i64,
}

/// A 7-series device read from a Project X-Ray database.
pub struct PrjxrayDevice {
    part: String,
    tile_names: Vec<String>,
    tiles: HashMap<String, TileId>,
    tile_types: Vec<TileType>,
    kinds: Vec<usize>,
    positions: Vec<(i64, i64)>,
    tile_at: HashMap<(i64, i64), u32>,
    links: HashMap<(usize, u32), Vec<Link>>,
    sites: Vec<Site>,
    site_names: HashMap<String, SiteId>,
    local_sites: Vec<Vec<Option<SiteId>>>,
    site_prefixes: HashMap<String, SiteId>,
}

fn tile_kind(tile: &TileJson) -> Result<TileKind, LoadError> {
    let mut aliases = tile.bits.values().filter_map(|block| {
        block.alias.as_ref().map(|alias| Alias {
            tile_type: alias.tile_type.clone(),
            first_word: alias.start_offset,
            words: block.words,
        })
    });
    let alias = aliases.next();
    if aliases.next().is_some() {
        return Err(LoadError::SeveralAliases {
            tile_type: tile.tile_type.clone(),
        });
    }
    Ok(TileKind {
        tile_type: tile.tile_type.clone(),
        alias,
    })
}

fn part_fabric(root: &Path, part: &str) -> Result<String, LoadError> {
    let mapping = root.join("mapping");
    let parts: HashMap<String, PartJson> = read_yaml(&mapping.join("parts.yaml"))?;
    let Some(entry) = parts.get(part) else {
        return Err(LoadError::UnknownPart {
            root: root.to_owned(),
            part: part.to_owned(),
        });
    };
    let path = mapping.join("devices.yaml");
    let devices: HashMap<String, DeviceJson> = read_yaml(&path)?;
    devices
        .get(&entry.device)
        .map(|device| device.fabric.clone())
        .ok_or_else(|| LoadError::UnknownDevice {
            path,
            device: entry.device.clone(),
        })
}

fn site_position(name: &str) -> Result<(&str, i64, i64), LoadError> {
    let bad_name = || LoadError::BadSiteName {
        name: name.to_owned(),
    };
    let (prefix, position) = name.rsplit_once("_X").ok_or_else(bad_name)?;
    let (x, y) = position.split_once('Y').ok_or_else(bad_name)?;
    Ok((
        prefix,
        x.parse().map_err(|_| bad_name())?,
        y.parse().map_err(|_| bad_name())?,
    ))
}

fn read_links(
    path: &Path,
    tile_types: &IndexMap<String, TileTypeJson>,
) -> Result<HashMap<(usize, u32), Vec<Link>>, LoadError> {
    let connections: Vec<TileConnectionJson> = read_json(path)?;
    let mut links: HashMap<(usize, u32), Vec<Link>> = HashMap::new();
    let wire = |tile_type: usize, name: &str| {
        let (type_name, data) = tile_types
            .get_index(tile_type)
            .expect("an index from the map");
        data.wires
            .get_index_of(name)
            .and_then(|index| u32::try_from(index).ok())
            .ok_or_else(|| LoadError::UnknownWire {
                tile_type: type_name.clone(),
                wire: name.to_owned(),
            })
    };
    for connection in connections {
        let (first, second) = &connection.tile_types;
        let (Some(first), Some(second)) = (
            tile_types.get_index_of(first),
            tile_types.get_index_of(second),
        ) else {
            continue;
        };
        let (dx, dy) = connection.grid_deltas;
        for (first_name, second_name) in &connection.wire_pairs {
            let (a, b) = (wire(first, first_name)?, wire(second, second_name)?);
            links.entry((first, a)).or_default().push(Link {
                dx,
                dy,
                tile_type: second,
                wire: b,
            });
            links.entry((second, b)).or_default().push(Link {
                dx: -dx,
                dy: -dy,
                tile_type: first,
                wire: a,
            });
        }
    }
    Ok(links)
}

impl PrjxrayDevice {
    /// Reads `part`, such as `xc7a35tcsg324-1`, from a family directory such as
    /// `prjxray-db/artix7`.
    pub fn load(root: &Path, part: &str) -> Result<Self, LoadError> {
        let fabric = root.join(part_fabric(root, part)?);
        let grid: IndexMap<String, TileJson> = read_json(&fabric.join("tilegrid.json"))?;
        let mut kinds: IndexMap<TileKind, ()> = IndexMap::new();
        let tile_kinds = grid
            .values()
            .map(|tile| Ok(kinds.insert_full(tile_kind(tile)?, ()).0))
            .collect::<Result<Vec<_>, LoadError>>()?;
        let mut json: IndexMap<String, TileTypeJson> = IndexMap::new();
        for kind in kinds.keys() {
            if !json.contains_key(&kind.tile_type) {
                let path = root.join(format!("tile_type_{}.json", kind.tile_type));
                json.insert(kind.tile_type.clone(), read_json(&path)?);
            }
        }
        let tile_types = kinds
            .keys()
            .map(|kind| {
                let (name_id, _, data) = json.get_full(&kind.tile_type).expect("read above");
                TileType::read(root, kind, data, name_id)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let links = read_links(&fabric.join("tileconn.json"), &json)?;

        let positions: Vec<_> = grid
            .values()
            .map(|tile| (tile.grid_x, tile.grid_y))
            .collect();
        let mut sites = Vec::new();
        let mut local_sites = Vec::with_capacity(grid.len());
        for ((data, tile), kind) in grid.values().zip(0..).zip(&tile_kinds) {
            let tile_type = &tile_types[*kind];
            let mut locals = vec![None; tile_type.sites.len()];
            let named = data
                .sites
                .iter()
                .map(|(name, site_type)| Ok((name, site_type, site_position(name)?)))
                .collect::<Result<Vec<_>, LoadError>>()?;
            for &(name, site_type, (prefix, x, y)) in &named {
                let peers = named.iter().filter(|(_, _, (p, _, _))| *p == prefix);
                let min_x = peers
                    .clone()
                    .map(|(_, _, (_, x, _))| *x)
                    .min()
                    .expect("itself");
                let min_y = peers.map(|(_, _, (_, _, y))| *y).min().expect("itself");
                let local = LocalSite {
                    prefix: prefix.to_owned(),
                    x: x - min_x,
                    y: y - min_y,
                };
                let local = tile_type.site_index.get(&local).copied();
                let id = SiteId(u32::try_from(sites.len()).expect("fewer than 2^32 sites"));
                if let Some(index) = local {
                    locals[index] = Some(id);
                }
                sites.push(Site {
                    name: name.clone(),
                    site_type: site_type.clone(),
                    tile,
                    local,
                    x,
                    y,
                });
            }
            local_sites.push(locals);
        }

        let mut device = Self {
            part: part.to_owned(),
            tiles: grid
                .keys()
                .zip(0..)
                .map(|(name, index)| (name.clone(), TileId(index)))
                .collect(),
            tile_names: grid.into_keys().collect(),
            tile_types,
            kinds: tile_kinds,
            tile_at: positions.iter().copied().zip(0..).collect(),
            positions,
            links,
            site_names: HashMap::new(),
            local_sites,
            site_prefixes: HashMap::new(),
            sites,
        };
        device.site_names = (device.sites.iter().zip(0..))
            .map(|(site, index)| (site.name.clone(), SiteId(index)))
            .collect();
        device.site_prefixes = (device.sites.iter().zip(0..))
            .filter(|(site, _)| site_scope(&site.site_type).is_some())
            .map(|(site, index)| (device.site_prefix(site, &site.site_type), SiteId(index)))
            .collect();
        Ok(device)
    }

    fn tile_type(&self, tile: u32) -> &TileType {
        &self.tile_types[self.kinds[tile as usize]]
    }

    fn arc(&self, pip: PipId) -> &Arc {
        &self.tile_type(pip.tile).arcs[pip.index as usize]
    }

    fn wire_name(&self, wire: WireId) -> String {
        let names = &self.tile_type(wire.tile).wire_names;
        format!(
            "{}/{}",
            self.tile_names[wire.tile as usize], names[wire.index as usize]
        )
    }

    fn site_prefix(&self, site: &Site, site_type: &str) -> String {
        let scope = site_scope(site_type).expect("a site type with a scope");
        format!(
            "{}.{}",
            self.tile_names[site.tile as usize],
            scope.prefix(site.x, site.y)
        )
    }

    fn scoped(&self, site: &Site, site_type: &str, name: &str) -> Result<String, Unsupported> {
        if site_scope(site_type).is_none() {
            return Err(Unsupported::UnknownSitePrefix {
                site_type: site_type.to_owned(),
                site: site.name.clone(),
            });
        }
        Ok(format!("{}.{name}", self.site_prefix(site, site_type)))
    }

    fn node_wires(&self, wire: WireId) -> BTreeSet<WireId> {
        let mut members = BTreeSet::from([wire]);
        let mut pending = vec![wire];
        while let Some(wire) = pending.pop() {
            let tile_type = self.tile_type(wire.tile);
            let Some(links) = self.links.get(&(tile_type.name_id, wire.index)) else {
                continue;
            };
            let (x, y) = self.positions[wire.tile as usize];
            for link in links {
                let Some(&other) = self.tile_at.get(&(x + link.dx, y + link.dy)) else {
                    continue;
                };
                if self.tile_type(other).name_id != link.tile_type {
                    continue;
                }
                let joined = WireId {
                    tile: other,
                    index: link.wire,
                };
                if members.insert(joined) {
                    pending.push(joined);
                }
            }
        }
        members
    }

    fn arcs_at(&self, node: NodeId, by_wire: impl Fn(&TileType) -> &[Vec<u32>]) -> Vec<PipId> {
        self.node_wires(node.0)
            .into_iter()
            .flat_map(|wire| {
                by_wire(self.tile_type(wire.tile))[wire.index as usize]
                    .iter()
                    .map(move |&index| PipId {
                        tile: wire.tile,
                        index,
                    })
            })
            .collect()
    }

    fn local_site(&self, tile: u32, local: usize) -> SiteId {
        self.local_sites[tile as usize][local].expect(
            "the tile grid has a site at every site of the tile type that a PIP or pin names",
        )
    }
}

impl Routing for PrjxrayDevice {
    type Tile = TileId;
    type Wire = WireId;
    type Pip = PipId;
    type Node = NodeId;

    fn part(&self) -> &str {
        &self.part
    }

    fn tile(&self, name: &str) -> Result<TileId, DeviceError> {
        self.tiles
            .get(name)
            .copied()
            .ok_or_else(|| DeviceError::UnknownTile {
                name: name.to_owned(),
            })
    }

    fn wire(&self, tile: TileId, name: &str) -> Result<WireId, DeviceError> {
        let index = self.tile_type(tile.0).wires.get(name).copied();
        index
            .map(|index| WireId {
                tile: tile.0,
                index,
            })
            .ok_or_else(|| DeviceError::UnknownWire {
                tile: self.tile_names[tile.0 as usize].clone(),
                name: name.to_owned(),
            })
    }

    fn pip(&self, source: WireId, destination: WireId) -> Result<PipId, DeviceError> {
        let arc = (source.tile == destination.tile)
            .then(|| {
                let arcs = &self.tile_type(source.tile).arc_by_wires;
                arcs.get(&(source.index, destination.index)).copied()
            })
            .flatten();
        arc.map(|index| PipId {
            tile: source.tile,
            index,
        })
        .ok_or_else(|| DeviceError::UnknownPip {
            from: self.wire_name(source),
            to: self.wire_name(destination),
        })
    }

    fn kind(&self, pip: PipId) -> PipKind {
        self.arc(pip).kind
    }

    fn feature(&self, pip: PipId) -> Result<SetFeature, Unsupported> {
        let arc = self.arc(pip);
        let name = format!("{}.{}", self.tile_names[pip.tile as usize], arc.feature);
        if arc.kind == PipKind::Undocumented {
            return Err(Unsupported::UndocumentedPip { name });
        }
        Ok(SetFeature::enabled(name, None))
    }

    fn resolve(&self, feature: &SetFeature) -> Result<Target<PipId, TileId>, DeviceError> {
        let full = feature.feature();
        let (tile_name, name) = full.split_once('.').unwrap_or((full, ""));
        let tile = self.tile(tile_name)?;
        let tile_type = self.tile_type(tile.0);
        let arc = tile_type.arc_by_feature.get(name).copied();
        let is_pseudo = arc.is_some_and(|arc| tile_type.arcs[arc as usize].kind.is_pseudo());
        let pseudo_bits = [0].into();
        let known = if is_pseudo {
            &pseudo_bits
        } else {
            tile_type
                .feature_bits
                .get(name)
                .ok_or_else(|| DeviceError::UnknownFeature {
                    tile_type: tile_type.name.clone(),
                    name: name.to_owned(),
                    feature: full.to_owned(),
                })?
        };
        let first = u64::from(feature.address().map_or(0, |address| address.low()));
        let missing = (first..first + feature.width())
            .find(|&bit| u32::try_from(bit).map_or(true, |bit| !known.contains(&bit)));
        if let Some(bit) = missing {
            return Err(DeviceError::UnknownBit {
                feature: full.to_owned(),
                bit,
            });
        }
        Ok(match arc {
            Some(index) => Target::Pip(PipId {
                tile: tile.0,
                index,
            }),
            None => Target::TileFeature {
                tile,
                name: name.to_owned(),
            },
        })
    }

    fn endpoints(&self, pip: PipId) -> (WireId, WireId) {
        let arc = self.arc(pip);
        let wire = |index| WireId {
            tile: pip.tile,
            index,
        };
        (wire(arc.source), wire(arc.destination))
    }

    fn node(&self, wire: WireId) -> NodeId {
        NodeId(
            *self
                .node_wires(wire)
                .first()
                .expect("a node holds its wire"),
        )
    }

    fn downhill(&self, node: NodeId) -> Vec<PipId> {
        self.arcs_at(node, |tile_type| &tile_type.downhill)
    }

    fn uphill(&self, node: NodeId) -> Vec<PipId> {
        self.arcs_at(node, |tile_type| &tile_type.uphill)
    }

    fn pip_name(&self, pip: PipId) -> PipName {
        let arc = self.arc(pip);
        let names = &self.tile_type(pip.tile).wire_names;
        PipName {
            tile: self.tile_names[pip.tile as usize].clone(),
            source: names[arc.source as usize].clone(),
            destination: names[arc.destination as usize].clone(),
        }
    }

    fn is_clock_pip(&self, pip: PipId) -> bool {
        let name = &self.tile_type(pip.tile).name;
        CLOCK_TILE_PREFIXES
            .iter()
            .any(|prefix| name.starts_with(prefix))
    }

    fn configuration(&self, pip: PipId) -> Result<Vec<SetFeature>, Unsupported> {
        let Some(passage) = &self.arc(pip).passage else {
            return Ok(vec![self.feature(pip)?]);
        };
        let site = &self.sites[self.local_site(pip.tile, passage.site).0 as usize];
        let route = route_through(&passage.site_type, &passage.source, &passage.destination)
            .ok_or_else(|| Unsupported::UnknownRouteThrough {
                site_type: passage.site_type.clone(),
                site: site.name.clone(),
                entry: passage.source.clone(),
                exit: passage.destination.clone(),
            })?;
        route
            .iter()
            .map(|(site_type, name)| {
                Ok(SetFeature::enabled(
                    self.scoped(site, site_type, name)?,
                    None,
                ))
            })
            .collect()
    }
}

impl Sites for PrjxrayDevice {
    type Site = SiteId;

    fn site(&self, name: &str) -> Result<SiteId, DeviceError> {
        self.site_names
            .get(name)
            .copied()
            .ok_or_else(|| DeviceError::UnknownSite {
                name: name.to_owned(),
            })
    }

    fn site_name(&self, site: SiteId) -> &str {
        &self.sites[site.0 as usize].name
    }

    fn site_type(&self, site: SiteId) -> &str {
        &self.sites[site.0 as usize].site_type
    }

    fn pin(&self, site: SiteId, name: &str) -> Result<WireId, DeviceError> {
        let placed = &self.sites[site.0 as usize];
        let pins = placed
            .local
            .map(|local| &self.tile_type(placed.tile).pins[local]);
        pins.and_then(|pins| pins.get(name))
            .map(|&index| WireId {
                tile: placed.tile,
                index,
            })
            .ok_or_else(|| DeviceError::UnknownPin {
                site: placed.name.clone(),
                name: name.to_owned(),
            })
    }

    fn pins(&self, node: NodeId) -> Vec<SitePin<SiteId>> {
        self.node_wires(node.0)
            .into_iter()
            .flat_map(|wire| {
                let pins = self.tile_type(wire.tile).pins_at.get(&wire.index);
                pins.into_iter().flatten().map(move |pin| SitePin {
                    site: self.local_site(wire.tile, pin.site),
                    name: pin.name.clone(),
                    direction: pin.direction,
                })
            })
            .collect()
    }

    fn tie_off(&self, wire: WireId) -> Option<Constant> {
        self.tile_type(wire.tile).tie_offs.get(&wire.index).copied()
    }

    fn site_feature(&self, site: SiteId, name: &str) -> Result<String, Unsupported> {
        let placed = &self.sites[site.0 as usize];
        self.scoped(placed, &placed.site_type, name)
    }

    fn find_site_feature(&self, name: &str) -> Option<SiteFeature<SiteId>> {
        name.match_indices('.').find_map(|(dot, _)| {
            self.site_prefixes
                .get(&name[..dot])
                .map(|&site| SiteFeature {
                    site,
                    name: name[dot + 1..].to_owned(),
                })
        })
    }

    fn site_through(&self, pip: PipId) -> Option<SiteId> {
        let passage = self.arc(pip).passage.as_ref()?;
        Some(self.local_site(pip.tile, passage.site))
    }
}
