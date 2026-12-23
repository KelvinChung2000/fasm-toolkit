use crate::design::{Constant, Pin, PipName, SettingValue, Version, WireName};
use crate::parser::is_name;
use crate::writer::Quoted;
use std::fmt::{self, Display, Formatter};

impl Display for Version {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::V1 => "1",
            Self::V2 => "2",
        })
    }
}

impl Display for Constant {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gnd => "1'b0",
            Self::Vcc => "1'b1",
        })
    }
}

impl PipName {
    /// The PIP as a design of `version` writes it.
    pub fn text(&self, version: Version) -> String {
        let Self {
            tile,
            source,
            destination,
        } = self;
        match version {
            Version::V1 => format!("{tile} {source} -> {destination}"),
            Version::V2 => format!("{tile}/{source} -> {destination}"),
        }
    }
}

/// The text of version 1.
impl Display for PipName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.text(Version::V1))
    }
}

impl Display for WireName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.tile, self.wire)
    }
}

fn starts_plain(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'$')
}

/// Whether `name` needs no backticks. Its brackets are in pairs.
fn is_plain(name: &str) -> bool {
    let depth = name.bytes().try_fold(0_usize, |depth, byte| match byte {
        b'[' => Some(depth + 1),
        b']' => depth.checked_sub(1),
        b'.' | b'/' => Some(depth),
        _ => starts_plain(byte).then_some(depth),
    });
    name.bytes().next().is_some_and(starts_plain) && depth == Some(0)
}

/// `name`, in backticks only if it needs them.
fn chosen(name: &str, is_plain: bool) -> impl Display {
    fmt::from_fn(move |f| match is_plain {
        true => f.write_str(name),
        false => write!(f, "`{name}`"),
    })
}

impl Display for Pin {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self { instance, name } = self;
        let instance = chosen(instance, is_plain(instance));
        let name = chosen(name, is_plain(name) && !name.contains(['.', '/']));
        write!(f, "{instance}.{name}")
    }
}

/// An option gets quotes only when it is not a name.
impl Display for SettingValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Option(option) if is_name(option) => f.write_str(option),
            Self::Option(option) => Quoted(option).fmt(f),
            Self::Number(number) => number.fmt(f),
        }
    }
}
