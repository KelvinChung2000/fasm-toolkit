use crate::model::Line;
use std::fmt::{self, Display, Formatter};
use std::ops::Range;

/// The FASM++ version that this crate reads and writes.
pub const VERSION: u32 = 1;

/// Where a statement sits in its text. `line` counts from one. `bytes` is known
/// when the statement was parsed from that text.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span {
    pub line: usize,
    pub bytes: Option<Range<usize>>,
}

/// A net that tie-off sites drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Constant {
    Gnd,
    Vcc,
}

impl Constant {
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Gnd => "gnd",
            Self::Vcc => "vcc",
        }
    }
}

/// The design's name and the part it targets.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Header {
    pub name: String,
    pub part: String,
}

/// A site in use. `lines` name its features without the site's prefix.
///
/// `span`, here and below, is `None` for a statement built in code. Equality ignores it.
#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub site_type: String,
    pub site: String,
    pub lines: Vec<Line>,
    pub span: Option<Span>,
}

/// A pin of an instance.
#[derive(Debug, Clone)]
pub struct Pin {
    pub instance: String,
    pub name: String,
    pub span: Option<Span>,
}

/// The names of a PIP from `source` to `destination` inside `tile`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PipName {
    pub tile: String,
    pub source: String,
    pub destination: String,
}

/// A PIP of a net.
#[derive(Debug, Clone)]
pub struct Pip {
    pub name: PipName,
    pub span: Option<Span>,
}

/// What drives a net.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Driver {
    Pin(Pin),
    Constant(Constant),
}

/// A routed net.
#[derive(Debug, Clone)]
pub struct Net {
    pub name: String,
    pub driver: Driver,
    pub sinks: Vec<Pin>,
    pub pips: Vec<Pip>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Line(Line),
    Instance(Instance),
    Net(Net),
}

/// A FASM++ file. A plain FASM file has no header and holds only lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Design {
    pub header: Option<Header>,
    pub items: Vec<Item>,
}

impl PartialEq for Instance {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, &self.site_type, &self.site, &self.lines)
            == (&other.name, &other.site_type, &other.site, &other.lines)
    }
}

impl PartialEq for Pin {
    fn eq(&self, other: &Self) -> bool {
        (&self.instance, &self.name) == (&other.instance, &other.name)
    }
}

impl PartialEq for Pip {
    fn eq(&self, other: &Self) -> bool {
        self.name == other.name
    }
}

impl PartialEq for Net {
    fn eq(&self, other: &Self) -> bool {
        (&self.name, &self.driver, &self.sinks, &self.pips)
            == (&other.name, &other.driver, &other.sinks, &other.pips)
    }
}

impl Eq for Instance {}
impl Eq for Pin {}
impl Eq for Pip {}
impl Eq for Net {}

impl Display for Constant {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(self.keyword())
    }
}

impl Display for PipName {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} {} -> {}", self.tile, self.source, self.destination)
    }
}

impl Display for Pip {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        self.name.fmt(f)
    }
}

struct Quoted<'a>(&'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str("\"")?;
        for character in self.0.chars() {
            if matches!(character, '"' | '\\') {
                f.write_str("\\")?;
            }
            write!(f, "{character}")?;
        }
        f.write_str("\"")
    }
}

impl Display for Pin {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", Quoted(&self.instance), self.name)
    }
}

impl Item {
    fn write(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Line(line) => writeln!(f, "{line}"),
            Self::Instance(instance) => {
                writeln!(
                    f,
                    "inst {} {} at {} {{",
                    Quoted(&instance.name),
                    instance.site_type,
                    instance.site
                )?;
                for line in &instance.lines {
                    writeln!(f, "  {line}")?;
                }
                writeln!(f, "}}")
            }
            Self::Net(net) => {
                match &net.driver {
                    Driver::Constant(constant) => {
                        writeln!(f, "net {} {constant} {{", Quoted(&net.name))?
                    }
                    Driver::Pin(pin) => {
                        writeln!(f, "net {} {{", Quoted(&net.name))?;
                        writeln!(f, "  outpin {pin}")?;
                    }
                }
                for sink in &net.sinks {
                    writeln!(f, "  inpin {sink}")?;
                }
                for pip in &net.pips {
                    writeln!(f, "  pip {pip}")?;
                }
                writeln!(f, "}}")
            }
        }
    }
}

/// FASM++ text that parses to an equal design. Items are apart by a blank line, but
/// lines next to each other stay together.
impl Display for Design {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let mut written = false;
        if let Some(header) = &self.header {
            writeln!(f, "fasmpp {VERSION}")?;
            writeln!(
                f,
                "design {} part {}",
                Quoted(&header.name),
                Quoted(&header.part)
            )?;
            written = true;
        }
        let mut after_line = false;
        for item in &self.items {
            let is_line = matches!(item, Item::Line(_));
            if written && !(is_line && after_line) {
                writeln!(f)?;
            }
            item.write(f)?;
            written = true;
            after_line = is_line;
        }
        Ok(())
    }
}
