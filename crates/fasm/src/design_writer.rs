use crate::design::{Constant, Pin, PipName, SettingValue, WireName};
use crate::language::{Name, Spelled};
use crate::writer::Quoted;
use std::fmt::{self, Display, Formatter};

impl Display for Constant {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Gnd => "1'b0",
            Self::Vcc => "1'b1",
        })
    }
}

impl Display for PipName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{} -> {}", self.tile, self.source, self.destination)
    }
}

impl Display for WireName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}/{}", self.tile, self.wire)
    }
}

impl Display for Pin {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let instance = Spelled(&self.instance);
        match Name::new(&self.name) {
            Some(name) => write!(f, "{instance}.{name}"),
            None => write!(f, "{instance}.{}", self.name),
        }
    }
}

/// An option is in double quotes unless it is a name.
impl Display for SettingValue {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Option(option) => match Name::new(option).filter(Name::is_plain) {
                Some(name) => name.fmt(f),
                None => Quoted(option).fmt(f),
            },
            Self::Number(number) => number.fmt(f),
        }
    }
}
