use crate::database::{LoadError, SiteJson, SitePinJson, TileTypeJson, database_rows};
use fasm_device::{Constant, PinDirection, PipKind};
use indexmap::IndexMap;
use std::collections::{HashMap, HashSet};
use std::path::Path;

const WORD_BITS: u32 = 32;

/// Words of another tile type whose features a tile borrows.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct Alias {
    pub tile_type: String,
    pub first_word: u32,
    pub words: u32,
}

impl Alias {
    fn covers(&self, path: &Path, bit: &str) -> Result<bool, LoadError> {
        let bad_bit = || LoadError::BadBit {
            path: path.to_owned(),
            bit: bit.to_owned(),
        };
        let (_, position) = bit
            .strip_prefix('!')
            .unwrap_or(bit)
            .split_once('_')
            .ok_or_else(bad_bit)?;
        let word = position.parse::<u32>().map_err(|_| bad_bit())? / WORD_BITS;
        Ok((self.first_word..self.first_word + self.words).contains(&word))
    }
}

/// Tiles with equal kinds have the same wires, PIPs and features.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct TileKind {
    pub tile_type: String,
    pub alias: Option<Alias>,
}

/// A site's prefix and its position inside the tile.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(crate) struct LocalSite {
    pub prefix: String,
    pub x: i64,
    pub y: i64,
}

pub(crate) struct LocalPin {
    pub site: usize,
    pub name: String,
    pub direction: PinDirection,
}

/// The site that a PIP passes through, and its pins on the way.
pub(crate) struct Passage {
    pub site: usize,
    pub site_type: String,
    pub source: String,
    pub destination: String,
}

pub(crate) struct Arc {
    pub source: u32,
    pub destination: u32,
    pub feature: String,
    pub kind: PipKind,
    pub passage: Option<Passage>,
}

pub(crate) struct TileType {
    pub name: String,
    pub name_id: usize,
    pub wires: HashMap<String, u32>,
    pub wire_names: Vec<String>,
    pub arcs: Vec<Arc>,
    pub arc_by_wires: HashMap<(u32, u32), u32>,
    pub arc_by_feature: HashMap<String, u32>,
    pub downhill: Vec<Vec<u32>>,
    pub uphill: Vec<Vec<u32>>,
    pub feature_bits: HashMap<String, HashSet<u32>>,
    pub sites: Vec<LocalSite>,
    pub site_index: HashMap<LocalSite, usize>,
    pub pins: Vec<IndexMap<String, u32>>,
    pub pins_at: HashMap<u32, Vec<LocalPin>>,
    pub tie_offs: HashMap<u32, Constant>,
}

fn split_bit(path: &Path, feature: &str) -> Result<(String, u32), LoadError> {
    let Some((name, index)) = feature.split_once('[') else {
        return Ok((feature.to_owned(), 0));
    };
    let index = index
        .strip_suffix(']')
        .unwrap_or(index)
        .parse()
        .map_err(|_| LoadError::BadBitIndex {
            path: path.to_owned(),
            feature: feature.to_owned(),
        })?;
    Ok((name.to_owned(), index))
}

fn read_feature_bits(
    root: &Path,
    kind: &TileKind,
) -> Result<HashMap<String, HashSet<u32>>, LoadError> {
    let tile_type = kind
        .alias
        .as_ref()
        .map_or(&kind.tile_type, |alias| &alias.tile_type);
    let mut bits: HashMap<String, HashSet<u32>> = HashMap::new();
    for suffix in ["", ".block_ram"] {
        let path = root.join(format!("segbits_{}{suffix}.db", tile_type.to_lowercase()));
        for (feature, row) in database_rows(&path, tile_type)? {
            let covered = match &kind.alias {
                None => true,
                Some(alias) => row
                    .split_whitespace()
                    .map(|bit| alias.covers(&path, bit))
                    .collect::<Result<Vec<_>, _>>()?
                    .into_iter()
                    .all(|covers| covers),
            };
            if covered {
                let (name, index) = split_bit(&path, &feature)?;
                bits.entry(name).or_default().insert(index);
            }
        }
    }
    Ok(bits)
}

fn read_pseudo_pips(root: &Path, tile_type: &str) -> Result<HashMap<String, PipKind>, LoadError> {
    let path = root.join(format!("ppips_{}.db", tile_type.to_lowercase()));
    database_rows(&path, tile_type)?
        .into_iter()
        .map(|(feature, tag)| {
            let kind = match tag.as_str() {
                "always" => PipKind::Always,
                "default" => PipKind::Default,
                "hint" => PipKind::Hint,
                _ => {
                    return Err(LoadError::UnknownPseudoPipTag {
                        path: path.clone(),
                        tag,
                    });
                }
            };
            Ok((feature, kind))
        })
        .collect()
}

fn pin_direction(pin: &SitePinJson) -> Result<PinDirection, LoadError> {
    match (pin.cap.is_some(), pin.res.is_some()) {
        (true, false) => Ok(PinDirection::Input),
        (false, true) => Ok(PinDirection::Output),
        _ => Err(LoadError::PinWithoutDirection {
            wire: pin.wire.clone(),
        }),
    }
}

fn local_site(site: &SiteJson) -> LocalSite {
    LocalSite {
        prefix: site.prefix.clone(),
        x: site.x_coord,
        y: site.y_coord,
    }
}

impl TileType {
    pub(crate) fn read(
        root: &Path,
        kind: &TileKind,
        data: &TileTypeJson,
        name_id: usize,
    ) -> Result<Self, LoadError> {
        let name = &kind.tile_type;
        let feature_bits = read_feature_bits(root, kind)?;
        let pseudo_pips = read_pseudo_pips(root, name)?;
        let wires: HashMap<String, u32> = data
            .wires
            .keys()
            .zip(0..)
            .map(|(wire, index)| (wire.clone(), index))
            .collect();
        let wire_index = |wire: &str| {
            wires
                .get(wire)
                .copied()
                .ok_or_else(|| LoadError::UnknownWire {
                    tile_type: name.clone(),
                    wire: wire.to_owned(),
                })
        };

        let mut sites = Vec::new();
        let mut site_index = HashMap::new();
        let mut pins = Vec::new();
        let mut pins_at: HashMap<u32, Vec<LocalPin>> = HashMap::new();
        let mut pins_by_wire: HashMap<&str, Vec<(usize, &str)>> = HashMap::new();
        let mut tie_offs = HashMap::new();
        for site in &data.sites {
            let local = local_site(site);
            let index = sites.len();
            if site_index.insert(local.clone(), index).is_some() {
                return Err(LoadError::DuplicateSite {
                    tile_type: name.clone(),
                    prefix: local.prefix,
                    x: local.x,
                    y: local.y,
                });
            }
            sites.push(local);
            let mut site_pins = IndexMap::new();
            for (pin_name, pin) in &site.site_pins {
                let Some(pin) = pin else { continue };
                let wire = wire_index(&pin.wire)?;
                site_pins.insert(pin_name.clone(), wire);
                pins_at.entry(wire).or_default().push(LocalPin {
                    site: index,
                    name: pin_name.clone(),
                    direction: pin_direction(pin)?,
                });
                pins_by_wire
                    .entry(pin.wire.as_str())
                    .or_default()
                    .push((index, pin_name.as_str()));
                if site.site_type == "TIEOFF" {
                    let constant = match pin_name.as_str() {
                        "HARD0" => Constant::Gnd,
                        "HARD1" => Constant::Vcc,
                        _ => {
                            return Err(LoadError::UnknownTieOff {
                                name: pin_name.clone(),
                            });
                        }
                    };
                    tie_offs.insert(wire, constant);
                }
            }
            pins.push(site_pins);
        }

        let passage = |source: &str, destination: &str| {
            let entries = pins_by_wire.get(source)?;
            let leaves = pins_by_wire.get(destination)?;
            entries.iter().find_map(|&(site, entry)| {
                let &(_, leave) = leaves.iter().find(|&&(other, _)| other == site)?;
                Some(Passage {
                    site,
                    site_type: data.sites[site].site_type.clone(),
                    source: entry.to_owned(),
                    destination: leave.to_owned(),
                })
            })
        };
        let mut arcs = Vec::new();
        for pip in data.pips.values() {
            let mut directions = vec![(&pip.src_wire, &pip.dst_wire)];
            match pip.is_directional.as_str() {
                "1" => {}
                "0" => directions.push((&pip.dst_wire, &pip.src_wire)),
                other => {
                    return Err(LoadError::UnknownDirectionality {
                        value: other.to_owned(),
                    });
                }
            }
            for (source, destination) in directions {
                let feature = format!("{destination}.{source}");
                let kind = if feature_bits.contains_key(&feature) {
                    PipKind::Programmable
                } else {
                    pseudo_pips
                        .get(&feature)
                        .copied()
                        .unwrap_or(PipKind::Undocumented)
                };
                arcs.push(Arc {
                    source: wire_index(source)?,
                    destination: wire_index(destination)?,
                    passage: passage(source, destination),
                    feature,
                    kind,
                });
            }
        }

        let mut downhill = vec![Vec::new(); wires.len()];
        let mut uphill = vec![Vec::new(); wires.len()];
        let mut arc_by_wires = HashMap::new();
        let mut arc_by_feature = HashMap::new();
        for (arc, index) in arcs.iter().zip(0..) {
            downhill[arc.source as usize].push(index);
            uphill[arc.destination as usize].push(index);
            arc_by_wires.insert((arc.source, arc.destination), index);
            arc_by_feature.insert(arc.feature.clone(), index);
        }
        Ok(Self {
            name: name.clone(),
            name_id,
            wire_names: data.wires.keys().cloned().collect(),
            wires,
            arcs,
            arc_by_wires,
            arc_by_feature,
            downhill,
            uphill,
            feature_bits,
            sites,
            site_index,
            pins,
            pins_at,
            tie_offs,
        })
    }
}
