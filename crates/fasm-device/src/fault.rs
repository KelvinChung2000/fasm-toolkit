use crate::{DeviceError, Repr};
use fasm::{PipName, SettingValue, Span, Version, WireName};
use std::fmt::{self, Display, Formatter};
use thiserror::Error;

/// What drives a wire in a design.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WireDriver {
    /// A plain FASM line that switches on a PIP.
    Feature(String),
    Outpin {
        instance: String,
        pin: String,
    },
    Pip {
        pip: PipName,
        net: String,
    },
}

impl Display for WireDriver {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Feature(feature) => f.write_str(feature),
            Self::Outpin { instance, pin } => write!(f, "outpin \"{instance}\" {pin}"),
            Self::Pip { pip, net } => write!(f, "PIP {pip} of net {}", Repr(net)),
        }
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

fn no_way(to: &str, drivers: &[PipName]) -> String {
    if drivers.is_empty() {
        return format!("The device has no PIP that drives {to}. Choose another wire");
    }
    let drivers = listed(drivers);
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

fn on_line(span: &Option<Span>) -> String {
    span.as_ref()
        .map_or_else(String::new, |span| format!(" on line {}", span.line))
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
        write!(f, "through {} {} {}", self.site, self.entry, self.exit)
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
    #[error("`{statement}` cannot be compiled yet. Remove it, or write out what it stands for")]
    UnsupportedStatement { statement: &'static str },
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
        "net {} has {drivers} drivers. Give it one outpin, or make it a gnd or vcc net",
        Repr(.net)
    )]
    NotOneDriver { net: String, drivers: usize },
    #[error("{driver} drives a wire that {other} already drives")]
    SecondDriver {
        driver: WireDriver,
        other: WireDriver,
    },
    #[error("no instance is called {}", Repr(.name))]
    UnknownInstance { name: String },
    #[error("PIP {pip} passes through the site of {}", Repr(.holder))]
    ThroughUsedSite { pip: PipName, holder: String },
    #[error("net {} does not reach PIP {pip}", Repr(.net))]
    UnreachedPip {
        net: String,
        pip: PipName,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach inpin \"{instance}\" {pin}", Repr(.net))]
    UnreachedSink {
        net: String,
        instance: String,
        pin: String,
        suggestions: Vec<PipName>,
    },
    #[error("net {} does not reach wire {wire}", Repr(.net))]
    UnreachedWire {
        net: String,
        wire: WireName,
        suggestions: Vec<PipName>,
    },
    #[error("wire {wire} of the route has no tile. Write its tile before it")]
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
        listed(.candidates)
    )]
    SeveralPipsForStep {
        from: String,
        to: String,
        candidates: Vec<PipName>,
    },
    #[error("PIP {pip} passes through a site. Write it in a route as the step `{through}`")]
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
        on_line(.other_span)
    )]
    SettingTwice {
        instance: String,
        setting: String,
        value: SettingValue,
        other: SettingValue,
        other_span: Option<Span>,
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
        "`{statement}` and `{other}`{} disagree on bit {bit} of {feature}{}. Change one of them",
        on_line(.other_span),
        table_entry(.entry)
    )]
    WordConflict {
        statement: String,
        other: String,
        other_span: Option<Span>,
        feature: String,
        bit: u64,
        /// The place of the bit in the table of the LUT equation, if one takes part.
        entry: Option<TableEntry>,
    },
    #[error(
        "feature {feature} and {other}{} disagree on bit {bit} of tile {tile}. Remove one of them",
        on_line(.other_span)
    )]
    BitConflict {
        feature: String,
        other: String,
        other_span: Option<Span>,
        tile: String,
        bit: u32,
    },
}

impl Fault {
    /// One word for the kind of fault. It stays the same when the text changes.
    pub fn code(&self) -> &'static str {
        match self {
            Self::NeedsVersion2 { .. } => "needs-version-2",
            Self::UnsupportedStatement { .. } => "unsupported-statement",
            Self::NoHeader => "no-header",
            Self::WrongPart { .. } => "wrong-part",
            Self::Device(error) => error.code(),
            Self::WrongSiteType { .. } => "wrong-site-type",
            Self::PlacedTwice { .. } => "placed-twice",
            Self::SiteTaken { .. } => "site-taken",
            Self::NotOneDriver { .. } => "not-one-driver",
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
}

/// A fault and the statement it is about. `span` is `None` when only a feature is
/// known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub fault: Fault,
    pub span: Option<Span>,
}

impl Diagnostic {
    pub fn line(&self) -> Option<u32> {
        self.span.as_ref().map(|span| span.line)
    }

    fn is_unsupported(&self) -> bool {
        matches!(self.fault, Fault::UnsupportedStatement { .. })
    }
}

/// The fault, then the PIPs that would join its net.
impl Display for Diagnostic {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.fault)?;
        if let Some((first, rest)) = self.fault.suggestions().split_first() {
            write!(f, ". To connect it, add pip {first}")?;
            for pip in rest {
                write!(f, " or pip {pip}")?;
            }
        }
        Ok(())
    }
}

/// Every fault found in a design, sorted by line. Faults without a line come first.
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
            match diagnostic.line() {
                Some(line) => write!(f, "line {line}: {diagnostic}")?,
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

/// The faults found so far.
#[derive(Default)]
pub(crate) struct Faults(Vec<Diagnostic>);

impl Faults {
    pub(crate) fn report(&mut self, fault: impl Into<Fault>, span: Option<&Span>) {
        self.0.push(Diagnostic {
            fault: fault.into(),
            span: span.cloned(),
        });
    }

    pub(crate) fn reporting<T>(
        &mut self,
        span: Option<&Span>,
        result: Result<T, impl Into<Fault>>,
    ) -> Option<T> {
        result.map_err(|fault| self.report(fault, span)).ok()
    }

    /// Fails if there is a fault. An unsupported statement hides the other faults, because the
    /// parts that it stands for are not there.
    pub(crate) fn into_result(mut self) -> Result<(), DesignError> {
        if self.0.is_empty() {
            return Ok(());
        }
        if self.0.iter().any(Diagnostic::is_unsupported) {
            self.0.retain(Diagnostic::is_unsupported);
        }
        self.0
            .sort_by_key(|diagnostic| diagnostic.line().unwrap_or(0));
        Err(DesignError {
            diagnostics: self.0,
        })
    }
}

impl From<Fault> for DesignError {
    fn from(fault: Fault) -> Self {
        Self {
            diagnostics: vec![Diagnostic { fault, span: None }],
        }
    }
}
