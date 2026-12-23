use crate::evaluate::ProgramFault;
use crate::{DeviceError, Direction, Repr};
use fasm::language::Target;
use fasm::{Call, Design, FileId, Pin, PipName, SettingValue, Span, Version, WireName};
use std::fmt::{self, Display, Formatter};
use std::ops::Range;
use std::path::PathBuf;
use thiserror::Error;

/// A part of a program in backticks, or as it is if it has some.
pub(crate) struct Code<'a>(pub(crate) &'a str);

impl Display for Code<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self.0.contains('`') {
            true => f.write_str(self.0),
            false => write!(f, "`{}`", self.0),
        }
    }
}

/// The name of a cell, a net or an instance as a program writes it, such as `a.b[3]`.
pub(crate) struct Spelled<'a>(pub(crate) &'a str);

impl Display for Spelled<'_> {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match Target::plain(self.0) {
            Some(_) => f.write_str(self.0),
            None => Code(self.0).fmt(f),
        }
    }
}

/// `pin` as a design of `version` writes it.
pub(crate) fn pin_text(pin: &Pin, version: Version) -> String {
    let Pin { instance, name } = pin;
    match version {
        Version::V1 => format!("\"{instance}\" {name}"),
        Version::V2 => format!("{}.{name}", Spelled(instance)),
    }
}

/// The name of a cell or a net in a fault of a design of `version`.
fn name_text(name: &str, version: Version) -> String {
    match version {
        Version::V1 => Repr(name).to_string(),
        Version::V2 => Code(name).to_string(),
    }
}

/// What drives a wire in a design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireDriver {
    /// A plain FASM line that switches on a PIP.
    Feature(String),
    Outpin {
        pin: Pin,
        version: Version,
    },
    Pip {
        pip: PipName,
        net: String,
        version: Version,
    },
}

impl Display for WireDriver {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Feature(feature) => f.write_str(feature),
            Self::Outpin { pin, version } => write!(f, "pin {}", pin_text(pin, *version)),
            Self::Pip { pip, net, version } => {
                write!(
                    f,
                    "PIP {} of net {}",
                    pip.text(*version),
                    name_text(net, *version)
                )
            }
        }
    }
}

/// What keeps a path from a part of the device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Obstacle {
    Driven {
        wire: WireName,
        driver: WireDriver,
    },
    /// The net has a route that starts or ends at the wire.
    Needed {
        wire: WireName,
        net: String,
    },
    ProhibitedWire {
        wire: WireName,
        place: Option<Location>,
    },
    ProhibitedPip {
        pip: PipName,
        place: Option<Location>,
    },
    UsedSite {
        site: String,
        holder: String,
    },
    ProhibitedSite {
        site: String,
        place: Option<Location>,
    },
    /// Another feature gives a bit of the PIP another value.
    OtherBits {
        pip: PipName,
    },
    /// The PIP is undocumented, or needs features in other tiles.
    Unsearched {
        pip: PipName,
    },
    /// Two PIPs of the path disagree on a bit.
    Shared,
    /// Each path of a long search is `Shared`.
    Unsettled {
        paths: usize,
    },
}

impl Display for Obstacle {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Driven { wire, driver } => write!(f, "{driver} already drives wire {wire}"),
            Self::Needed { wire, net } => write!(f, "net {} needs wire {wire}", Code(net)),
            Self::ProhibitedWire { wire, place } => {
                write!(f, "wire {wire} is prohibited{}", located(place))
            }
            Self::ProhibitedPip { pip, place } => {
                let pip = pip.text(Version::V2);
                write!(f, "PIP {pip} is prohibited{}", located(place))
            }
            Self::UsedSite { site, holder } => {
                write!(f, "Bel {site} already holds {}", Code(holder))
            }
            Self::ProhibitedSite { site, place } => {
                write!(f, "Bel {site} is prohibited{}", located(place))
            }
            Self::OtherBits { pip } => {
                let pip = pip.text(Version::V2);
                write!(f, "PIP {pip} disagrees with a bit that is already set")
            }
            Self::Unsearched { pip } => write!(
                f,
                "PIP {} is undocumented or needs features in other tiles",
                pip.text(Version::V2)
            ),
            Self::Shared => f.write_str("two of its PIPs disagree on a bit"),
            Self::Unsettled { paths } => write!(
                f,
                "two of its PIPs disagree on a bit (as on each of the first {paths} paths)"
            ),
        }
    }
}

fn no_path(from: &str, to: &str, obstacle: &Option<Obstacle>) -> String {
    match obstacle {
        Some(obstacle) => format!(
            "free path leads from {from} to {to}. The shortest path stops because {obstacle}. \
             `route` moves no net, so make room or write the steps"
        ),
        None => format!(
            "path leads from {from} to {to}. PIPs that need features in other tiles are not \
             searched. Write the steps, or choose another end"
        ),
    }
}

fn served(parts: &[String]) -> String {
    match parts {
        [part] => format!("is {part}"),
        _ => format!("serves {}", parts.join(", ")),
    }
}

fn listed<T: Display>(parts: &[T]) -> String {
    let parts: Vec<_> = parts.iter().map(ToString::to_string).collect();
    parts.join(", ")
}

fn listed_pips(pips: &[PipName]) -> String {
    let pips: Vec<_> = (pips.iter()).map(|pip| pip.text(Version::V2)).collect();
    pips.join(", ")
}

fn no_way(to: &str, drivers: &[PipName]) -> String {
    if drivers.is_empty() {
        return format!("The device has no PIP that drives {to}. Choose another wire");
    }
    let drivers = listed_pips(drivers);
    format!("Write the steps to one of the PIPs that drive {to}: {drivers}")
}

fn paths(known: &[Through]) -> String {
    match known {
        [] => "It has no paths. Choose another Bel".to_owned(),
        _ => {
            let paths: Vec<_> = known.iter().map(|path| format!("`{path}`")).collect();
            format!("Its paths are {}", listed(&paths))
        }
    }
}

/// The file and the line of a statement. `file` is `None` for the main file.
fn write_place(f: &mut Formatter<'_>, file: &Option<PathBuf>, line: u32) -> fmt::Result {
    match file {
        None => write!(f, "line {line}"),
        Some(file) => write!(f, "line {line} of {}", file.display()),
    }
}

/// The call of a macro or a function that a statement is part of. It prints as
/// `sr = column(...) on line 9`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Via {
    pub call: String,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
}

impl Display for Via {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(&self.call)?;
        if let Some(line) = self.line {
            f.write_str(" on ")?;
            write_place(f, &self.file, line)?;
        }
        Ok(())
    }
}

/// Where a statement is. `file` is `None` for the main file. `via` has the calls that the
/// statement is part of, the inner one first. It prints as `line 7 (via sr = column(...) on line 9)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    pub file: Option<PathBuf>,
    pub line: u32,
    pub bytes: Option<Range<u32>>,
    pub via: Vec<Via>,
}

impl Display for Location {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write_place(f, &self.file, self.line)?;
        for (index, via) in self.via.iter().enumerate() {
            write!(f, "{}{via}", if index == 0 { " (via " } else { ", " })?;
        }
        f.write_str(if self.via.is_empty() { "" } else { ")" })
    }
}

/// The files and the calls that the spans of a design refer to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub(crate) files: &'a [PathBuf],
    pub(crate) calls: &'a [Call],
}

impl<'a> Sources<'a> {
    pub(crate) fn of(design: &'a Design) -> Self {
        Self {
            files: &design.files,
            calls: &design.calls,
        }
    }

    pub(crate) fn file(self, file: FileId) -> Option<PathBuf> {
        if file == FileId::MAIN {
            return None;
        }
        self.files.get(file.0 as usize).cloned()
    }

    pub(crate) fn locate(self, span: &Span) -> Location {
        let mut via = Vec::new();
        let mut inner = span.via;
        while let Some(call) = inner {
            let Call { text, span } = &self.calls[call.index()];
            via.push(Via {
                call: text.clone(),
                file: span.as_ref().and_then(|span| self.file(span.file)),
                line: span.as_ref().map(|span| span.line),
            });
            inner = span.as_ref().and_then(|span| span.via);
        }
        Location {
            file: self.file(span.file),
            line: span.line,
            bytes: span.bytes.clone(),
            via,
        }
    }
}

pub(crate) fn located(place: &Option<Location>) -> String {
    (place.as_ref()).map_or_else(String::new, |place| format!(" on {place}"))
}

fn table_entry(entry: &Option<TableEntry>) -> String {
    entry
        .as_ref()
        .map_or_else(String::new, |entry| format!(", which is {entry}"))
}

/// A path through the inside of a site. It prints as the two steps of a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Through {
    pub site: String,
    pub entry: String,
    pub exit: String,
}

impl Display for Through {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        let Self { site, entry, exit } = self;
        write!(f, "{site}.{entry} -> {site}.{exit}")
    }
}

/// An entry of the table of a LUT output. Input `i` has the value of bit `i` of `index`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TableEntry {
    pub output: String,
    pub index: u64,
    pub inputs: Vec<String>,
}

impl Display for TableEntry {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "entry {} of {}", self.index, self.output)?;
        let value = |place: usize| self.index >> place & 1;
        let inputs: Vec<_> = (self.inputs.iter().enumerate())
            .map(|(place, input)| format!("{input}={}", value(place)))
            .collect();
        write!(f, " ({})", inputs.join(", "))
    }
}

/// One fault in a design. The text matches fasm-toolkit's Python messages.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum Fault {
    #[error(
        "`{statement}` needs FASM++ {}. Give the design a header with that version",
        Version::V2
    )]
    NeedsVersion2 { statement: &'static str },
    #[error(
        "the design already has version {}. Use the design as it is",
        Version::V2
    )]
    AlreadyUpgraded,
    #[error("the path from {from} to {to} is open. Run `route` to fill it, or write its steps")]
    OpenGap { from: String, to: String },
    #[error("the file {} is not read. Read the design with `load_design`", Repr(.path))]
    UnreadImport { path: String },
    #[error(
        "the device has no {site_type} at step {needed} {direction} from {start}. The last one is \
         at step {found}. Start at another Bel, or go fewer steps"
    )]
    TooFewSites {
        start: String,
        site_type: String,
        direction: Direction,
        found: u64,
        needed: u64,
    },
    #[error(
        "macro {} fits at no Bel. The other faults here are those at {bel}. Correct the macro, \
         or give it other arguments",
        Code(.expression)
    )]
    NoAnchor { expression: String, bel: String },
    #[error(
        "macro {} fits at no Bel, because the device has none of the type of its parameter. \
         Correct the type",
        Code(.expression)
    )]
    NoBelOfType { expression: String },
    #[error(
        "macros {} and {} both give a black box called {name}. Write them to two files",
        Code(.first),
        Code(.second)
    )]
    SameBlackBox {
        name: String,
        first: String,
        second: String,
    },
    #[error(
        "bus {} of macro {} has no port {}. Number the ports of a bus from 0 without a gap",
        Code(.bus),
        Code(.name),
        Code(&format!("{bus}[{missing}]"))
    )]
    BusGap {
        name: String,
        bus: String,
        missing: i64,
    },
    #[error(
        "bus {} of macro {} has inputs and outputs. Give the outputs a bus of their own",
        Code(.bus),
        Code(.name)
    )]
    MixedBus { name: String, bus: String },
    #[error(
        "Verilog and VHDL tools cannot read the name {}. Rename it with visible ASCII characters \
         and no spaces",
        Code(.0)
    )]
    UnwritableHdlName(String),
    #[error(
        "the design has no header. Start it with `fasmpp {}` and a `design` line, or lift it if \
         it is the FASM of nextpnr",
        Version::V1
    )]
    NoHeader,
    #[error("the design targets {design}, but the device {}", served(.parts))]
    WrongPart { design: String, parts: Vec<String> },
    #[error(transparent)]
    Device(#[from] DeviceError),
    #[error(transparent)]
    Program(#[from] ProgramFault),
    #[error("Bel {site} is a {actual}, not a {expected}")]
    WrongSiteType {
        site: String,
        actual: String,
        expected: String,
    },
    #[error("cell {} is placed twice", Repr(.instance))]
    PlacedTwice { instance: String },
    #[error("Bel {site} already holds {}", Repr(.holder))]
    SiteTaken { site: String, holder: String },
    #[error(
        "net {} has {drivers} drivers. Give it one driver, which is a pin or a constant",
        Repr(.net)
    )]
    NotOneDriver { net: String, drivers: usize },
    #[error("net {} is both `1'b0` and `1'b1`. Make two nets of it", Repr(.0))]
    TwoConstants(String),
    #[error(
        "{user} uses Bel {site}, which is prohibited{}. Choose another Bel, or change the \
         `prohibit`",
        located(.place)
    )]
    ProhibitedSite {
        site: String,
        /// The cell, or the PIP that passes through the site.
        user: String,
        place: Option<Location>,
    },
    #[error(
        "net {} uses wire {wire}, which is prohibited{}. Choose another path, or change the \
         `prohibit`",
        Code(.net),
        located(.place)
    )]
    ProhibitedWire {
        net: String,
        wire: WireName,
        place: Option<Location>,
    },
    #[error(
        "net {} uses PIP {}, which is prohibited{}. Choose another path, or change the `prohibit`",
        Code(.net),
        .pip.text(Version::V2),
        located(.place)
    )]
    ProhibitedPip {
        net: String,
        pip: PipName,
        place: Option<Location>,
    },
    #[error("no net is called {}. Correct the name, or put `*` for any text", Code(.0))]
    UnknownNet(String),
    #[error("no {}", no_path(.from, .to, .obstacle))]
    NoPath {
        from: String,
        to: String,
        /// What is on the shortest path, or `None` if the device has no path.
        obstacle: Option<Obstacle>,
    },
    #[error("{driver} drives a wire that {other} already drives")]
    SecondDriver {
        driver: WireDriver,
        other: WireDriver,
    },
    #[error("no cell is called {}", Repr(.name))]
    UnknownInstance { name: String },
    #[error("PIP {} passes through the Bel of {}", .pip.text(*.version), name_text(.holder, *.version))]
    ThroughUsedSite {
        pip: PipName,
        holder: String,
        version: Version,
    },
    #[error("net {} does not reach PIP {}", name_text(.net, *.version), .pip.text(*.version))]
    UnreachedPip {
        net: String,
        pip: PipName,
        version: Version,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach pin {}", name_text(.net, *.version), pin_text(.pin, *.version))]
    UnreachedSink {
        net: String,
        pin: Pin,
        version: Version,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach wire {wire}", Code(.net))]
    UnreachedWire {
        net: String,
        wire: WireName,
        suggestions: Vec<PipName>,
    },
    #[error("wire {wire} of the path has no tile. Write it as `TILE/{wire}`")]
    StepWithoutTile { wire: String },
    #[error("no PIP leads from {from} to {to}. {}", no_way(.to, .drivers))]
    NoPipForStep {
        from: String,
        to: String,
        /// The PIPs that drive the end of the step from elsewhere.
        drivers: Vec<PipName>,
    },
    #[error(
        "{} PIPs lead from {from} to {to}: {}. Write the source wire of one of them as a step \
         before it",
        .candidates.len(),
        listed_pips(.candidates)
    )]
    SeveralPipsForStep {
        from: String,
        to: String,
        candidates: Vec<PipName>,
    },
    #[error(
        "PIP {} passes through a Bel. Write it in a path as `{through}`",
        .pip.text(Version::V2)
    )]
    HiddenThrough { pip: PipName, through: Through },
    #[error("Bel {} has no path from {} to {}. {}", .through.site, .through.entry, .through.exit, paths(.known))]
    NoPathThrough {
        through: Through,
        known: Vec<Through>,
    },
    #[error(
        "setting {setting} of Bel {site} has no option {option}. Its options are {}",
        listed(.known)
    )]
    UnknownOption {
        site: String,
        setting: String,
        option: SettingValue,
        known: Vec<SettingValue>,
    },
    #[error("setting {setting} of Bel {site} is a number of {width} bits, not {option}")]
    OptionForNumber {
        site: String,
        setting: String,
        option: SettingValue,
        width: u32,
    },
    #[error("{value} does not fit in the {width} bits of setting {setting} of Bel {site}")]
    NumberTooWide {
        site: String,
        setting: String,
        value: SettingValue,
        width: u32,
    },
    #[error(
        "setting {setting} of cell {} is {value} here, but {other}{}. Keep one of them",
        Code(.instance),
        located(.other_place)
    )]
    SettingTwice {
        instance: String,
        setting: String,
        value: SettingValue,
        other: SettingValue,
        other_place: Option<Location>,
    },
    #[error("LUT {lut} of Bel {site} has no output {output}. Its outputs are {}", listed(.known))]
    UnknownLutOutput {
        site: String,
        lut: String,
        output: String,
        known: Vec<String>,
    },
    #[error(
        "output {output} of LUT {lut} of Bel {site} has no input {input}. Its inputs are {}",
        listed(.known)
    )]
    UnknownLutInput {
        site: String,
        lut: String,
        output: String,
        input: String,
        known: Vec<String>,
    },
    #[error(
        "output {output} of LUT {lut} of Bel {site} is right only while input {input} is high, \
         but net {} uses that pin. Tie {input} to a `1'b1` net, or write {input} in the \
         equation, such as `{input} & f | ~{input} & g`",
        Code(.net)
    )]
    LutInputNotHigh {
        site: String,
        lut: String,
        output: String,
        input: String,
        net: String,
    },
    #[error(
        "`{statement}` and `{other}`{} disagree on bit {bit} of {feature}{}. Change one of them",
        located(.other_place),
        table_entry(.entry)
    )]
    WordConflict {
        statement: String,
        other: String,
        other_place: Option<Location>,
        feature: String,
        bit: u64,
        /// The place of the bit in the table of the LUT equation, if one takes part.
        entry: Option<TableEntry>,
    },
    #[error(
        "feature {feature} and {other}{} disagree on bit {bit} of tile {tile}. Remove one of them",
        located(.other_place)
    )]
    BitConflict {
        feature: String,
        other: String,
        other_place: Option<Location>,
        tile: String,
        bit: u32,
    },
}

impl Fault {
    /// One word for the kind of fault. It stays the same when the text changes.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NeedsVersion2 { .. } => "needs-version-2",
            Self::AlreadyUpgraded => "already-upgraded",
            Self::OpenGap { .. } => "open-gap",
            Self::UnreadImport { .. } => "unread-import",
            Self::TooFewSites { .. } => "too-few-sites",
            Self::NoAnchor { .. } => "no-anchor",
            Self::NoBelOfType { .. } => "no-bel-of-type",
            Self::SameBlackBox { .. } => "same-black-box",
            Self::BusGap { .. } => "bus-gap",
            Self::MixedBus { .. } => "mixed-bus",
            Self::UnwritableHdlName(_) => "unwritable-hdl-name",
            Self::NoHeader => "no-header",
            Self::WrongPart { .. } => "wrong-part",
            Self::Device(error) => error.code(),
            Self::Program(fault) => fault.code(),
            Self::WrongSiteType { .. } => "wrong-site-type",
            Self::PlacedTwice { .. } => "placed-twice",
            Self::SiteTaken { .. } => "site-taken",
            Self::NotOneDriver { .. } => "not-one-driver",
            Self::TwoConstants(_) => "two-constants",
            Self::ProhibitedSite { .. } => "prohibited-site",
            Self::ProhibitedWire { .. } => "prohibited-wire",
            Self::ProhibitedPip { .. } => "prohibited-pip",
            Self::UnknownNet(_) => "unknown-net",
            Self::NoPath { .. } => "no-path",
            Self::SecondDriver { .. } => "second-driver",
            Self::UnknownInstance { .. } => "unknown-instance",
            Self::ThroughUsedSite { .. } => "through-used-site",
            Self::UnreachedPip { .. } => "unreached-pip",
            Self::UnreachedSink { .. } => "unreached-sink",
            Self::UnreachedWire { .. } => "unreached-wire",
            Self::StepWithoutTile { .. } => "step-without-tile",
            Self::NoPipForStep { .. } => "no-pip-for-step",
            Self::SeveralPipsForStep { .. } => "several-pips-for-step",
            Self::HiddenThrough { .. } => "hidden-through",
            Self::NoPathThrough { .. } => "no-path-through",
            Self::UnknownOption { .. } => "unknown-option",
            Self::OptionForNumber { .. } => "option-for-number",
            Self::NumberTooWide { .. } => "number-too-wide",
            Self::SettingTwice { .. } => "setting-twice",
            Self::UnknownLutOutput { .. } => "unknown-lut-output",
            Self::UnknownLutInput { .. } => "unknown-lut-input",
            Self::LutInputNotHigh { .. } => "lut-input-not-high",
            Self::WordConflict { .. } => "word-conflict",
            Self::BitConflict { .. } => "bit-conflict",
        }
    }

    /// The PIPs that each join the net at this fault.
    pub fn suggestions(&self) -> &[PipName] {
        match self {
            Self::UnreachedPip { suggestions, .. }
            | Self::UnreachedSink { suggestions, .. }
            | Self::UnreachedWire { suggestions, .. } => suggestions,
            _ => &[],
        }
    }

    /// The version whose form [`suggestions`](Self::suggestions) have in the text.
    pub fn version(&self) -> Version {
        match self {
            Self::UnreachedPip { version, .. } | Self::UnreachedSink { version, .. } => *version,
            _ => Version::V2,
        }
    }

    /// The statements for [`suggestions`](Self::suggestions).
    fn missing_statements(&self) -> Vec<String> {
        (self.suggestions().iter())
            .map(|pip| match self.version() {
                Version::V1 => format!("pip {pip}"),
                Version::V2 => format!("`{}`", pip.text(Version::V2)),
            })
            .collect()
    }
}

/// A fault and the place of the statement it is about. `location` is `None` when only a
/// feature is known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub fault: Fault,
    pub location: Option<Location>,
}

impl Diagnostic {
    pub fn line(&self) -> Option<u32> {
        self.location.as_ref().map(|location| location.line)
    }

    /// Whether `route` can add what is missing.
    fn is_open(&self) -> bool {
        matches!(self.fault, Fault::OpenGap { .. })
    }
}

/// The fault, then the PIPs that would join its net.
impl Display for Diagnostic {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.fault)?;
        match self.fault.missing_statements().as_slice() {
            [] => Ok(()),
            pips => write!(f, ". To connect it, add {}", pips.join(" or ")),
        }
    }
}

/// Every fault found in a design, sorted by file and line. Faults without a line come first.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub struct DesignError {
    pub diagnostics: Vec<Diagnostic>,
}

impl Display for DesignError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (index, diagnostic) in self.diagnostics.iter().enumerate() {
            if index > 0 {
                f.write_str("\n")?;
            }
            match &diagnostic.location {
                Some(location) => write!(f, "{location}: {diagnostic}")?,
                None => write!(f, "{diagnostic}")?,
            }
        }
        Ok(())
    }
}

impl From<Box<Fault>> for Fault {
    fn from(fault: Box<Fault>) -> Self {
        *fault
    }
}

impl From<DeviceError> for Box<Fault> {
    fn from(error: DeviceError) -> Self {
        Box::new(error.into())
    }
}

impl From<ProgramFault> for Box<Fault> {
    fn from(fault: ProgramFault) -> Self {
        Box::new(fault.into())
    }
}

/// The faults found so far in a design.
pub(crate) struct Faults<'a> {
    pub(crate) sources: Sources<'a>,
    pub(crate) found: Vec<Diagnostic>,
}

impl<'a> Faults<'a> {
    pub(crate) fn new(sources: Sources<'a>) -> Self {
        Self {
            sources,
            found: Vec::new(),
        }
    }

    pub(crate) fn report(&mut self, fault: impl Into<Fault>, span: Option<&Span>) {
        self.found.push(Diagnostic {
            fault: fault.into(),
            location: span.map(|span| self.sources.locate(span)),
        });
    }

    /// Reports each part of `design` that version 1 does not have.
    pub(crate) fn report_newer_parts(&mut self, design: &Design) {
        for (statement, span) in design.newer_parts() {
            self.report(Fault::NeedsVersion2 { statement }, span);
        }
    }

    pub(crate) fn reporting<T>(
        &mut self,
        span: Option<&Span>,
        result: Result<T, impl Into<Fault>>,
    ) -> Option<T> {
        result.map_err(|fault| self.report(fault, span)).ok()
    }
}

/// Fails if there is a fault.
pub(crate) fn settled(found: Vec<Diagnostic>) -> Result<(), DesignError> {
    if found.is_empty() {
        return Ok(());
    }
    Err(sorted(found))
}

/// Fails if there is a fault other than a gap. Returns the gaps.
pub(crate) fn settled_but_open(found: Vec<Diagnostic>) -> Result<Vec<Diagnostic>, DesignError> {
    if found.iter().all(Diagnostic::is_open) {
        return Ok(found);
    }
    Err(sorted(found))
}

/// `error` without the gaps.
pub(crate) fn without_open(DesignError { diagnostics }: DesignError) -> DesignError {
    let others = diagnostics.into_iter().filter(|found| !found.is_open());
    DesignError {
        diagnostics: others.collect(),
    }
}

/// The error for `found`.
pub(crate) fn sorted(mut found: Vec<Diagnostic>) -> DesignError {
    found.sort_by_cached_key(|found| {
        let file = found.location.as_ref().and_then(|place| place.file.clone());
        (file, found.line().unwrap_or(0))
    });
    DesignError { diagnostics: found }
}

impl From<Fault> for DesignError {
    fn from(fault: Fault) -> Self {
        Self {
            diagnostics: vec![Diagnostic {
                fault,
                location: None,
            }],
        }
    }
}
