use crate::evaluate::ProgramFault;
use crate::reserve::Keeper;
use crate::{DeviceError, Repr};
use fasm::{
    Design, Direction, FileId, Pin, PipName, PlacedCopy, SettingValue, Span, Step, Version,
    WireName,
};
use std::fmt::{self, Display, Formatter};
use std::ops::Range;
use std::path::PathBuf;
use thiserror::Error;

/// `pin` as a design of `version` writes it.
fn pin_text(pin: &Pin, version: Version) -> String {
    match version {
        Version::V1 => format!("\"{}\" {}", pin.instance, pin.name),
        Version::V2 => pin.to_string(),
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
    /// The nets outside a macro, through its port.
    Port(String),
}

impl Display for WireDriver {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Feature(feature) => f.write_str(feature),
            Self::Outpin { pin, version } => match version {
                Version::V1 => write!(f, "outpin {}", pin_text(pin, *version)),
                Version::V2 => write!(f, "pin {pin}"),
            },
            Self::Pip { pip, net, version } => {
                write!(f, "PIP {} of net {}", pip.text(*version), Repr(net))
            }
            Self::Port(port) => write!(f, "port {}", Repr(port)),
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
    Reserved {
        wire: WireName,
        keeper: Keeper,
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
    ReservedSite {
        site: String,
        keeper: Keeper,
        place: Option<Location>,
    },
    /// Another feature gives a bit of the PIP another value.
    OtherBits {
        pip: PipName,
    },
    /// The copy has no PIP in the place of this one, which is where the macro is written.
    Missing {
        pip: PipName,
    },
    /// The PIP in the place of this one is undocumented, or needs features in other tiles.
    Unsearched {
        pip: PipName,
    },
    /// The copy has the PIPs, but their wires are not on one node.
    Apart,
    /// Two parts of the path need the same wire or bit.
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
            Self::Needed { wire, net } => write!(f, "net {} needs wire {wire}", Repr(net)),
            Self::Reserved {
                wire,
                keeper,
                place,
            } => write!(f, "wire {wire} is {}{}", keeper.state(), located(place)),
            Self::ProhibitedPip { pip, place } => {
                let pip = pip.text(Version::V2);
                write!(f, "PIP {pip} is prohibited{}", located(place))
            }
            Self::UsedSite { site, holder } => {
                write!(f, "site {site} already holds {}", Repr(holder))
            }
            Self::ReservedSite {
                site,
                keeper,
                place,
            } => write!(f, "site {site} is {}{}", keeper.state(), located(place)),
            Self::OtherBits { pip } => {
                let pip = pip.text(Version::V2);
                write!(f, "PIP {pip} disagrees with a bit that is already set")
            }
            Self::Missing { pip } => {
                let pip = pip.text(Version::V2);
                write!(f, "the device has nothing like PIP {pip}")
            }
            Self::Unsearched { pip } => write!(
                f,
                "PIP {} is undocumented or needs features in other tiles",
                pip.text(Version::V2)
            ),
            Self::Apart => f.write_str("the wires do not join"),
            Self::Shared => f.write_str("two parts need the same wire or bit"),
            Self::Unsettled { paths } => write!(
                f,
                "two parts need the same wire or bit (as on each of the first {paths} paths)"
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
        [] => "It has no paths. Choose another site".to_owned(),
        _ => {
            let paths: Vec<_> = known.iter().map(|path| format!("`{path}`")).collect();
            format!("Its paths are {}", listed(&paths))
        }
    }
}

/// The file and the line of a statement. `file` is `None` for the main file.
fn write_place(f: &mut Formatter<'_>, file: &Option<PathBuf>, line: Option<u32>) -> fmt::Result {
    match (line, file) {
        (Some(line), None) => write!(f, "line {line}"),
        (Some(line), Some(file)) => write!(f, "line {line} of {}", file.display()),
        (None, Some(file)) => write!(f, "{}", file.display()),
        (None, None) => f.write_str("the main file"),
    }
}

/// The `inst` statement of a copy that a statement is part of. It prints as
/// `inst u on line 9`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Via {
    pub copy: String,
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
}

impl Display for Via {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "inst {}", self.copy)?;
        if self.line.is_some() {
            f.write_str(" on ")?;
            write_place(f, &self.file, self.line)?;
        }
        Ok(())
    }
}

/// Where a statement is. `file` is `None` for the main file, and `line` for the header of
/// an imported one that is built in code. `via` has the copies that the statement is part of,
/// the inner one first. It prints as `line 7 (via inst u on line 9)`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Location {
    pub file: Option<PathBuf>,
    pub line: Option<u32>,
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

/// The files and the copies that the spans of a design refer to.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Sources<'a> {
    pub(crate) files: &'a [PathBuf],
    pub(crate) copies: &'a [PlacedCopy],
}

impl<'a> Sources<'a> {
    pub(crate) fn of(design: &'a Design) -> Self {
        Self {
            files: &design.files,
            copies: &design.copies,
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
        while let Some(copy) = inner {
            let PlacedCopy { name, span } = &self.copies[copy.index()];
            via.push(Via {
                copy: name.clone(),
                file: span.as_ref().and_then(|span| self.file(span.file)),
                line: span.as_ref().and_then(written_line),
            });
            inner = span.as_ref().and_then(|span| span.via);
        }
        Location {
            file: self.file(span.file),
            line: written_line(span),
            bytes: span.bytes.clone(),
            via,
        }
    }
}

/// The line of a statement, unless it is built in code.
fn written_line(span: &Span) -> Option<u32> {
    (span.line > 0).then_some(span.line)
}

pub(crate) fn located(place: &Option<Location>) -> String {
    (place.as_ref()).map_or_else(String::new, |place| format!(" on {place}"))
}

fn known_names(kind: &str, known: &[String]) -> String {
    match known {
        [] => format!("There are no {kind}"),
        _ => format!("The {kind} are {}", known.join(", ")),
    }
}

/// What a name in a design belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Macro,
    Instance,
    Copy,
    Port,
}

impl Display for Named {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Macro => "macro",
            Self::Instance => "instance",
            Self::Copy => "copy",
            Self::Port => "port",
        })
    }
}

fn start_hint(start: &str, copies: usize) -> String {
    match copies {
        0 => "Correct the name, or move this line below the instance".to_owned(),
        count => format!(
            "Name one of its copies, {start}[0] to {start}[{}]",
            count - 1
        ),
    }
}

fn table_entry(entry: &Option<TableEntry>) -> String {
    entry
        .as_ref()
        .map_or_else(String::new, |entry| format!(", which is {entry}"))
}

/// A path through the inside of a site. It prints as the step of a route.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Through {
    pub site: String,
    pub entry: String,
    pub exit: String,
}

impl Display for Through {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}({} -> {})", self.site, self.entry, self.exit)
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
        "`{statement}` has no place in an upgraded design. Run `elaborate` first, which writes \
         out what it stands for"
    )]
    NeedsElaboration { statement: &'static str },
    #[error("the path from {from} to {to} is open. Run `route` to fill it, or write its steps")]
    OpenGap { from: String, to: String },
    #[error(
        "`route` changes the main file only, so what is open here stays open. Run `route` on \
         this file first"
    )]
    OpenInImport,
    #[error("the file {} is not read. Read the design with `load_design`", Repr(.path))]
    UnreadImport { path: String },
    #[error("{kind} {} is there twice. The other one is{}. Rename one of them", Repr(.name), located(.other))]
    DeclaredTwice {
        kind: Named,
        name: String,
        other: Option<Location>,
    },
    #[error("no macro is called {}. {}", Repr(.name), known_names("macros", .known))]
    UnknownMacro { name: String, known: Vec<String> },
    #[error(
        "{} is neither a site type of the device nor a macro. {}",
        Repr(.name),
        known_names("macros", .known)
    )]
    UnknownKind { name: String, known: Vec<String> },
    #[error("macro {} has the name of a site type of the device. Rename it", Repr(.0))]
    MacroIsSiteType(String),
    #[error(
        "only a macro can have several copies, but {kind} is a site type. Write one `inst` for \
         each site of {}",
        Repr(.name)
    )]
    ArrayOfSites { name: String, kind: String },
    #[error(
        "{} is a copy of macro {}, which has its own statements. Remove the block, or change the \
         macro",
        Repr(.name),
        Repr(.kind)
    )]
    CopyWithBody { name: String, kind: String },
    #[error("{} is neither a site nor an instance above this line. {}", Repr(.start), start_hint(.start, *.copies))]
    UnknownStart {
        start: String,
        /// The number of copies if `start` is an array.
        copies: usize,
    },
    #[error(
        "{} is a site and also an instance at site {site}. Rename the instance, or write the \
         site where the steps start",
        Repr(.start)
    )]
    AmbiguousStart { start: String, site: String },
    #[error(
        "the steps {direction} from {start} need a {site_type} at step {needed}, but the last one \
         is at step {found}. Choose another start or fewer steps"
    )]
    TooFewSites {
        start: String,
        site_type: String,
        direction: Direction,
        found: u64,
        needed: u64,
    },
    #[error("no copy is called {}. {}", Repr(.name), known_names("copies", .known))]
    UnknownCopy { name: String, known: Vec<String> },
    #[error("copy {} has no port {}. {}", Repr(.copy), Repr(.name), known_names("ports", .known))]
    UnknownPort {
        copy: String,
        name: String,
        known: Vec<String>,
    },
    #[error(
        "the anchor {} of macro {} is not one of its instances. {}",
        Repr(.anchor),
        Repr(.name),
        known_names("instances", .known)
    )]
    UnknownAnchor {
        name: String,
        anchor: String,
        known: Vec<String>,
    },
    #[error(
        "macro {} places itself, as {}. Remove one of these `inst` statements",
        Repr(.0[0].as_str()),
        .0.join(" -> ")
    )]
    MacroCycle(Vec<String>),
    #[error("net {} has the port {}, but only a net in a macro can have one", Repr(.net), Repr(.port))]
    PortOutsideMacro { net: String, port: String },
    #[error(
        "{written} of copy {} moves to column {column}, row {row}, which is outside the grid of \
         {columns} by {rows} tiles. Choose another site for the copy",
        Repr(.copy)
    )]
    OutsideGrid {
        copy: String,
        /// A site or a tile, as the macro names it.
        written: String,
        column: i32,
        row: i32,
        columns: i32,
        rows: i32,
    },
    #[error(
        "site {site} of copy {} moves to tile {tile}, which has no such site. Choose another \
         site for the copy",
        Repr(.copy)
    )]
    MovedSiteMissing {
        copy: String,
        site: String,
        tile: String,
    },
    #[error(
        "site {site} of copy {} is a {expected}, but moves to {moved}, which is a {actual}. \
         Choose another site for the copy",
        Repr(.copy)
    )]
    MovedSiteType {
        copy: String,
        site: String,
        expected: String,
        moved: String,
        actual: String,
    },
    #[error(
        "the anchor {anchor} of copy {} cannot move to {site}, which has another place in its \
         tile. {}",
        Repr(.copy),
        .same_place.as_ref().map_or_else(
            || "Choose a site in another tile".to_owned(),
            |site| format!("Choose {site}"),
        )
    )]
    AnchorSite {
        copy: String,
        anchor: String,
        site: String,
        /// The site of the tile that has the same place in it as the anchor.
        same_place: Option<String>,
    },
    #[error(
        "wire {wire} of copy {} moves to tile {tile}, which has no such wire. Choose another \
         site for the copy",
        Repr(.copy)
    )]
    MovedWireMissing {
        copy: String,
        wire: WireName,
        tile: String,
    },
    #[error(
        "port {} of copy {} is in net {} and in net {}. Join it in one of them",
        Repr(.port),
        Repr(.copy),
        Repr(.net),
        Repr(.other)
    )]
    PortInTwoNets {
        copy: String,
        port: String,
        net: String,
        other: String,
    },
    #[error("input port {} of copy {} is not connected. End a path at it", Repr(.port), Repr(.copy))]
    UnconnectedPort { copy: String, port: String },
    #[error("`{0}` has several ends, so it can only be the last step of a path. Name one of them")]
    EndsInsidePath(Step),
    #[error("`{0}` is a port of a copy, not a pin of an instance. Write a path that has it")]
    PortAsPin(Pin),
    #[error("the design has no macros, so it has no black boxes. Add a `macro`")]
    NoMacros,
    #[error(
        "macro {} has the port {} and a bus with the same name. Rename one of them",
        Repr(.name),
        Repr(.port)
    )]
    ScalarAndBus { name: String, port: String },
    #[error(
        "bus {} of macro {} has no port {}. Number the ports of a bus from 0 without a gap",
        Repr(.bus),
        Repr(.name),
        Repr(&format!("{bus}[{missing}]"))
    )]
    BusGap {
        name: String,
        bus: String,
        missing: u32,
    },
    #[error(
        "bus {} of macro {} has inputs and outputs. Give the outputs a bus of their own",
        Repr(.bus),
        Repr(.name)
    )]
    MixedBus { name: String, bus: String },
    #[error(
        "Verilog and VHDL tools cannot read the name {}. Rename it with visible ASCII characters \
         and no spaces",
        Repr(.0)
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
    #[error("site {site} is a {actual}, not a {expected}")]
    WrongSiteType {
        site: String,
        actual: String,
        expected: String,
    },
    #[error("instance {} is placed twice", Repr(.instance))]
    PlacedTwice { instance: String },
    #[error("site {site} already holds {}", Repr(.holder))]
    SiteTaken { site: String, holder: String },
    #[error(
        "net {} has {drivers} drivers. Give it one outpin, or make it a constant net",
        Repr(.net)
    )]
    NotOneDriver { net: String, drivers: usize },
    #[error("net {} is both `1'b0` and `1'b1`. Make two nets of it", Repr(.0))]
    TwoConstants(String),
    #[error(
        "{user} uses site {site}, which is {}{}. Choose another site, or change the `{}`",
        .keeper.state(),
        located(.place),
        .keeper.keyword()
    )]
    ReservedSite {
        site: String,
        /// The instance, or the PIP that passes through the site.
        user: String,
        keeper: Keeper,
        place: Option<Location>,
    },
    #[error(
        "net {} uses wire {wire}, which is {}{}. Choose another path, or change the `{}`",
        Repr(.net),
        .keeper.state(),
        located(.place),
        .keeper.keyword()
    )]
    ReservedWire {
        net: String,
        wire: WireName,
        keeper: Keeper,
        place: Option<Location>,
    },
    #[error(
        "net {} uses PIP {}, which is prohibited{}. Choose another path, or change the `prohibit`",
        Repr(.net),
        .pip.text(Version::V2),
        located(.place)
    )]
    ProhibitedPip {
        net: String,
        pip: PipName,
        place: Option<Location>,
    },
    #[error(
        "no tile between {from} and {to} has the wire {}. Remove it from the wires after \
         `except`",
        Repr(.wire)
    )]
    UnknownExceptWire {
        wire: String,
        from: String,
        to: String,
    },
    #[error("no net is called {}. Correct the name, or put `*` for any text", Repr(.0))]
    UnknownNet(String),
    #[error("no {}", no_path(.from, .to, .obstacle))]
    NoPath {
        from: String,
        to: String,
        /// What is on the shortest path, or `None` if the device has no path.
        obstacle: Option<Obstacle>,
    },
    #[error(
        "no path from {from} to {to} is free in every copy. The best path for the others stops \
         in copy {}, because {obstacle}. Place the copy elsewhere, or write the steps",
        Repr(.copy)
    )]
    NoPathInCopy {
        from: String,
        to: String,
        copy: String,
        obstacle: Obstacle,
    },
    #[error("{driver} drives a wire that {other} already drives")]
    SecondDriver {
        driver: WireDriver,
        other: WireDriver,
    },
    #[error("no instance is called {}", Repr(.name))]
    UnknownInstance { name: String },
    #[error("PIP {} passes through the site of {}", .pip.text(*.version), Repr(.holder))]
    ThroughUsedSite {
        pip: PipName,
        holder: String,
        version: Version,
    },
    #[error("net {} does not reach PIP {}", Repr(.net), .pip.text(*.version))]
    UnreachedPip {
        net: String,
        pip: PipName,
        version: Version,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach inpin {}", Repr(.net), pin_text(.pin, *.version))]
    UnreachedSink {
        net: String,
        pin: Pin,
        version: Version,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach wire {wire}", Repr(.net))]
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
        "PIP {} passes through a site. Write it in a path as the step `{through}`",
        .pip.text(Version::V2)
    )]
    HiddenThrough { pip: PipName, through: Through },
    #[error("site {} has no path from {} to {}. {}", .through.site, .through.entry, .through.exit, paths(.known))]
    NoPathThrough {
        through: Through,
        known: Vec<Through>,
    },
    #[error(
        "setting {setting} of site {site} has no option {option}. Its options are {}",
        listed(.known)
    )]
    UnknownOption {
        site: String,
        setting: String,
        option: SettingValue,
        known: Vec<SettingValue>,
    },
    #[error("setting {setting} of site {site} is a number of {width} bits, not {option}")]
    OptionForNumber {
        site: String,
        setting: String,
        option: SettingValue,
        width: u32,
    },
    #[error("{value} does not fit in the {width} bits of setting {setting} of site {site}")]
    NumberTooWide {
        site: String,
        setting: String,
        value: SettingValue,
        width: u32,
    },
    #[error(
        "setting {setting} of instance {} is {value} here, but {other}{}. Keep one of them",
        Repr(.instance),
        located(.other_place)
    )]
    SettingTwice {
        instance: String,
        setting: String,
        value: SettingValue,
        other: SettingValue,
        other_place: Option<Location>,
    },
    #[error("LUT {lut} of site {site} has no output {output}. Its outputs are {}", listed(.known))]
    UnknownLutOutput {
        site: String,
        lut: String,
        output: String,
        known: Vec<String>,
    },
    #[error(
        "output {output} of LUT {lut} of site {site} has no input {input}. Its inputs are {}",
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
        "output {output} of LUT {lut} of site {site} is right only while input {input} is high, \
         but net {} uses that pin. Tie {input} to a `1'b1` net, or write {input} in the \
         equation, such as `{input} & f | ~{input} & g`",
        Repr(.net)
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
            Self::NeedsElaboration { .. } => "needs-elaboration",
            Self::OpenGap { .. } => "open-gap",
            Self::OpenInImport => "open-in-import",
            Self::UnreadImport { .. } => "unread-import",
            Self::DeclaredTwice { .. } => "declared-twice",
            Self::UnknownMacro { .. } => "unknown-macro",
            Self::UnknownKind { .. } => "unknown-kind",
            Self::MacroIsSiteType(_) => "macro-is-site-type",
            Self::ArrayOfSites { .. } => "array-of-sites",
            Self::CopyWithBody { .. } => "copy-with-body",
            Self::UnknownStart { .. } => "unknown-start",
            Self::AmbiguousStart { .. } => "ambiguous-start",
            Self::TooFewSites { .. } => "too-few-sites",
            Self::UnknownCopy { .. } => "unknown-copy",
            Self::UnknownPort { .. } => "unknown-port",
            Self::UnknownAnchor { .. } => "unknown-anchor",
            Self::MacroCycle(_) => "macro-cycle",
            Self::PortOutsideMacro { .. } => "port-outside-macro",
            Self::OutsideGrid { .. } => "outside-grid",
            Self::MovedSiteMissing { .. } => "moved-site-missing",
            Self::MovedSiteType { .. } => "moved-site-type",
            Self::AnchorSite { .. } => "anchor-site",
            Self::MovedWireMissing { .. } => "moved-wire-missing",
            Self::PortInTwoNets { .. } => "port-in-two-nets",
            Self::UnconnectedPort { .. } => "unconnected-port",
            Self::EndsInsidePath(_) => "ends-inside-path",
            Self::PortAsPin(_) => "port-as-pin",
            Self::NoMacros => "no-macros",
            Self::ScalarAndBus { .. } => "scalar-and-bus",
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
            Self::ReservedSite { .. } => "reserved-site",
            Self::ReservedWire { .. } => "reserved-wire",
            Self::ProhibitedPip { .. } => "prohibited-pip",
            Self::UnknownExceptWire { .. } => "unknown-except-wire",
            Self::UnknownNet(_) => "unknown-net",
            Self::NoPath { .. } => "no-path",
            Self::NoPathInCopy { .. } => "no-path-in-copy",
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
            .map(|pip| format!("pip {}", pip.text(self.version())))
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
        self.location.as_ref().and_then(|location| location.line)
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

/// Why a statement is left out.
#[derive(Debug, Clone)]
pub(crate) enum Stop {
    Fault(Box<Fault>),
    /// It needs a part that is already a fault.
    Reported,
}

impl<T: Into<Fault>> From<T> for Stop {
    fn from(fault: T) -> Self {
        Self::Fault(Box::new(fault.into()))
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
