use fasm_device::Repr;
use indexmap::IndexMap;
use serde::Deserialize;
use serde::de::{DeserializeOwned, IgnoredAny};
use std::io;
use std::path::{Path, PathBuf};
use thiserror::Error;

/// A database that cannot be read, or that breaks a rule of the format.
#[derive(Debug, Error)]
pub enum LoadError {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: {source}", path.display())]
    Json {
        path: PathBuf,
        source: serde_path_to_error::Error<serde_json::Error>,
    },
    #[error("{}: {source}", path.display())]
    Yaml {
        path: PathBuf,
        source: Box<serde_saphyr::Error>,
    },
    #[error("{} has no part {}", root.display(), Repr(.part))]
    UnknownPart { root: PathBuf, part: String },
    #[error("{} names device {device}, which has no fabric", path.display())]
    UnknownDevice { path: PathBuf, device: String },
    #[error("{}: {} is not a {tile_type} feature", path.display(), Repr(.name))]
    ForeignFeature {
        path: PathBuf,
        name: String,
        tile_type: String,
    },
    #[error("{}: unknown pseudo PIP tag {}", path.display(), Repr(.tag))]
    UnknownPseudoPipTag { path: PathBuf, tag: String },
    #[error("{}: {} has no bit index", path.display(), Repr(.feature))]
    BadBitIndex { path: PathBuf, feature: String },
    #[error("{}: {} is not a bit", path.display(), Repr(.bit))]
    BadBit { path: PathBuf, bit: String },
    #[error("a {tile_type} tile has more than one alias")]
    SeveralAliases { tile_type: String },
    #[error("unknown is_directional value {}", Repr(.value))]
    UnknownDirectionality { value: String },
    #[error("the pin at wire {wire} needs either a cap or a res value")]
    PinWithoutDirection { wire: String },
    #[error("tile type {tile_type} has no wire {}", Repr(.wire))]
    UnknownWire { tile_type: String, wire: String },
    #[error("tile type {tile_type} has two sites at {prefix} X{x}Y{y}")]
    DuplicateSite {
        tile_type: String,
        prefix: String,
        x: i64,
        y: i64,
    },
    #[error("tie-off pin {} drives no known constant", Repr(.name))]
    UnknownTieOff { name: String },
    #[error("site name {} has no _X<x>Y<y> position", Repr(.name))]
    BadSiteName { name: String },
}

#[derive(Deserialize)]
pub(crate) struct PartJson {
    pub device: String,
}

#[derive(Deserialize)]
pub(crate) struct DeviceJson {
    pub fabric: String,
}

#[derive(Deserialize)]
pub(crate) struct PipJson {
    pub src_wire: String,
    pub dst_wire: String,
    pub is_directional: String,
}

#[derive(Deserialize)]
pub(crate) struct SitePinJson {
    pub wire: String,
    pub cap: Option<IgnoredAny>,
    pub res: Option<IgnoredAny>,
}

#[derive(Deserialize)]
pub(crate) struct SiteJson {
    pub prefix: String,
    #[serde(rename = "type")]
    pub site_type: String,
    pub x_coord: i64,
    pub y_coord: i64,
    pub site_pins: IndexMap<String, Option<SitePinJson>>,
}

#[derive(Deserialize)]
pub(crate) struct TileTypeJson {
    pub wires: IndexMap<String, IgnoredAny>,
    pub pips: IndexMap<String, PipJson>,
    pub sites: Vec<SiteJson>,
}

#[derive(Deserialize)]
pub(crate) struct TileConnectionJson {
    pub tile_types: (String, String),
    pub grid_deltas: (i64, i64),
    pub wire_pairs: Vec<(String, String)>,
}

#[derive(Deserialize)]
pub(crate) struct AliasJson {
    #[serde(rename = "type")]
    pub tile_type: String,
    pub start_offset: u32,
}

#[derive(Deserialize)]
pub(crate) struct BitsJson {
    pub words: u32,
    pub alias: Option<AliasJson>,
}

#[derive(Deserialize)]
pub(crate) struct TileJson {
    #[serde(rename = "type")]
    pub tile_type: String,
    pub bits: IndexMap<String, BitsJson>,
    pub grid_x: i64,
    pub grid_y: i64,
    pub sites: IndexMap<String, String>,
}

pub(crate) fn read_text(path: &Path) -> Result<String, LoadError> {
    std::fs::read_to_string(path).map_err(|source| LoadError::Io {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn read_json<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    let text = read_text(path)?;
    let mut json = serde_json::Deserializer::from_str(&text);
    serde_path_to_error::deserialize(&mut json).map_err(|source| LoadError::Json {
        path: path.to_owned(),
        source,
    })
}

pub(crate) fn read_yaml<T: DeserializeOwned>(path: &Path) -> Result<T, LoadError> {
    serde_saphyr::from_str(&read_text(path)?).map_err(|source| LoadError::Yaml {
        path: path.to_owned(),
        source: Box::new(source),
    })
}

/// Each feature name without its tile type, and the rest of its row. A missing file
/// has no rows.
pub(crate) fn database_rows(
    path: &Path,
    tile_type: &str,
) -> Result<Vec<(String, String)>, LoadError> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    read_text(path)?
        .lines()
        .map(|row| {
            let (name, rest) = row.split_once(' ').unwrap_or((row, ""));
            match name.split_once('.') {
                Some((prefix, feature)) if prefix == tile_type && !feature.is_empty() => {
                    Ok((feature.to_owned(), rest.trim().to_owned()))
                }
                _ => Err(LoadError::ForeignFeature {
                    path: path.to_owned(),
                    name: name.to_owned(),
                    tile_type: tile_type.to_owned(),
                }),
            }
        })
        .collect()
}
