use crate::error::ValidationError;
use crate::model::{Annotation, Line, Value, ValueFormat};
use std::num::NonZeroU32;
use std::ops::Range;
use std::path::PathBuf;

/// A version of the FASM++ language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Version {
    V1,
    V2,
}

/// The place of a file in [`Design::files`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FileId(pub u32);

impl FileId {
    /// The file that a design was read from, and not one that it imports.
    pub const MAIN: Self = Self(0);
}

/// The place of a call in [`Design::calls`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CallId(NonZeroU32);

/// Where a statement sits in its text. `line` counts from one. `bytes` is known when the
/// statement was parsed from that text. `via` is the call that it is part of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span {
    pub line: u32,
    pub bytes: Option<Range<u32>>,
    pub file: FileId,
    pub via: Option<CallId>,
}

impl CallId {
    /// The ID of `Design::calls[index]`.
    pub fn new(index: usize) -> Self {
        let number = u32::try_from(index + 1).ok().and_then(NonZeroU32::new);
        Self(number.expect("fewer calls than `u32::MAX`"))
    }

    pub fn index(self) -> usize {
        self.0.get() as usize - 1
    }
}

/// A net that tie-off sites drive. It prints as `1'b0` or `1'b1`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Constant {
    Gnd,
    Vcc,
}

impl Constant {
    /// `gnd` or `vcc`, the text of version 1.
    pub fn keyword(self) -> &'static str {
        match self {
            Self::Gnd => "gnd",
            Self::Vcc => "vcc",
        }
    }
}

/// The language version of a file, the design's name and the part it targets.
/// `version_comment` is the text after a `#` on the `fasmpp` line, and `design_comment` the
/// one on the `design` line, which has the `span`. Equality ignores it.
#[derive(Debug, Clone)]
pub struct Header {
    pub version: Version,
    pub name: String,
    pub part: String,
    pub version_comment: Option<String>,
    pub design_comment: Option<String>,
    pub span: Option<Span>,
}

/// A line of plain FASM. Its span covers the whole line.
///
/// `span`, here and below, is `None` for a statement built in code. Equality ignores it.
#[derive(Debug, Clone)]
pub struct LineStatement {
    pub line: Line,
    pub span: Option<Span>,
}

/// A site in use. `kind` is the name of its type, as the text of version 1 writes it.
///
/// `comment`, here and below, is the text after a `#` on the same line. `closing_comment` is
/// the one after the `}`. Only version 1 has them.
#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub kind: String,
    pub site: String,
    pub comment: Option<String>,
    pub statements: Vec<InstanceStatement>,
    pub closing_comment: Option<String>,
    pub span: Option<Span>,
}

/// A statement of an instance. A line names its feature without the site's prefix.
/// Version 1 has lines only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceStatement {
    Line(LineStatement),
    Setting(Setting),
    Lut(Lut),
}

/// `NAME = VALUE`, a setting of a site.
#[derive(Debug, Clone)]
pub struct Setting {
    pub name: String,
    pub value: SettingValue,
    pub annotations: Vec<Annotation>,
    pub comment: Option<String>,
    pub span: Option<Span>,
}

/// The value of a setting. `O6` and `"1.0"` are options, `42` and `64'hF0F0` are numbers.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum SettingValue {
    Option(String),
    Number(Number),
}

/// A value and the width before its `'`, if one is written. The value fits the width.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Number {
    value: Value,
    width: Option<u64>,
}

impl Number {
    /// Fails if `value` needs more bits than `width`, or is plain and has a `width`.
    pub fn new(value: Value, width: Option<u64>) -> Result<Self, ValidationError> {
        match width {
            Some(width) if value.format == ValueFormat::Plain => {
                Err(ValidationError::PlainWithWidth { width })
            }
            Some(width) if value.bits.bits() > width => Err(ValidationError::NumberTooWide {
                value: value.bits,
                width,
            }),
            _ => Ok(Self { value, width }),
        }
    }

    /// `int` as FASM writes it without a base, or `None` if it is negative.
    pub fn from_int(int: i64) -> Option<Self> {
        let value = Value {
            bits: u64::try_from(int).ok()?.into(),
            format: ValueFormat::Plain,
        };
        Some(Self { value, width: None })
    }

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn width(&self) -> Option<u64> {
        self.width
    }
}

/// `NAME.OUTPUT = FUNCTION`, the equation of one LUT output.
#[derive(Debug, Clone)]
pub struct Lut {
    pub name: String,
    pub output: String,
    pub function: Expression,
    pub annotations: Vec<Annotation>,
    pub comment: Option<String>,
    pub span: Option<Span>,
}

/// A Boolean function of LUT inputs. `~` binds tightest, then `&`, `^` and `|`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Expression {
    Constant(bool),
    Input(String),
    Not(Box<Expression>),
    And(Box<Expression>, Box<Expression>),
    Xor(Box<Expression>, Box<Expression>),
    Or(Box<Expression>, Box<Expression>),
}

impl Expression {
    /// The function and all its parts, each after its operands and the left one first. A
    /// loop over them is safe for a function of any depth, but recursion is not.
    pub fn postorder(&self) -> Vec<&Expression> {
        let mut parts = Vec::new();
        let mut pending = vec![self];
        while let Some(part) = pending.pop() {
            parts.push(part);
            match part {
                Self::Constant(_) | Self::Input(_) => {}
                Self::Not(operand) => pending.push(operand),
                Self::And(left, right) | Self::Xor(left, right) | Self::Or(left, right) => {
                    pending.extend([&**left, &**right]);
                }
            }
        }
        parts.reverse();
        parts
    }
}

/// `INSTANCE.NAME`, a pin of an instance.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Pin {
    pub instance: String,
    pub name: String,
}

/// The names of a wire and its tile.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct WireName {
    pub tile: String,
    pub wire: String,
}

/// The names of a PIP from `source` to `destination` inside `tile`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PipName {
    pub tile: String,
    pub source: String,
    pub destination: String,
}

/// A routed net. `constant` is set when the net says that tie-off sites drive it. The start of
/// a route can say it too.
#[derive(Debug, Clone)]
pub struct Net {
    pub name: String,
    pub constant: Option<Constant>,
    pub comment: Option<String>,
    pub statements: Vec<NetStatement>,
    pub closing_comment: Option<String>,
    pub span: Option<Span>,
}

/// A statement of a net. A comment on its own line has no `kind`.
#[derive(Debug, Clone)]
pub struct NetStatement {
    pub kind: Option<NetStatementKind>,
    pub comment: Option<String>,
    pub span: Option<Span>,
}

/// Version 1 has no `Route`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum NetStatementKind {
    Outpin(Pin),
    Inpin(Pin),
    Pip(PipName),
    Route(Route),
}

/// `START -> STEP ~> STEP`, a path through the fabric with at least one hop.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Route {
    pub start: RouteStart,
    pub hops: Vec<Hop>,
}

/// A step and how the route gets to it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Hop {
    pub link: Link,
    pub step: Step,
}

/// `->` is a path. `~>` is a gap, whose path is not known yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Link {
    Path,
    Gap,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RouteStart {
    Pin(Pin),
    Wire(WireName),
    Constant(Constant),
}

impl RouteStart {
    /// The tile that a wire at the start gives to the steps after it.
    pub fn tile(&self) -> Option<&str> {
        match self {
            Self::Wire(name) => Some(&name.tile),
            Self::Pin(_) | Self::Constant(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    Pin(Pin),
    /// Without a `tile`, the wire is in the tile of the last wire before it.
    Wire {
        tile: Option<String>,
        wire: String,
    },
    /// `SITE.ENTRY -> SITE.EXIT`, a path through the inside of `site`.
    Through {
        site: String,
        entry: String,
        exit: String,
    },
}

/// `prohibit(PLACE)`, a part of the device that no net and no instance of the design may use.
#[derive(Debug, Clone)]
pub struct Prohibit {
    pub kind: ProhibitKind,
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ProhibitKind {
    Bel(String),
    Wire(WireName),
    /// The wires of the PIP stay free.
    Pip(PipName),
    /// The tiles between two corners.
    Region {
        from: String,
        to: String,
    },
}

/// Version 1 has no `Prohibit`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Line(LineStatement),
    Instance(Instance),
    Net(Net),
    Prohibit(Prohibit),
}

/// A FASM++ file. A plain FASM file has no header and holds only lines.
///
/// Spans refer to `files`, the main file first and empty for a text without a path, and to
/// `calls`. Equality ignores both.
#[derive(Debug, Clone, Default)]
pub struct Design {
    pub header: Option<Header>,
    pub items: Vec<Item>,
    pub files: Vec<PathBuf>,
    pub calls: Vec<Call>,
}

/// A call of a macro or a function whose parts are written out, such as `u = column(...)`. The
/// `span` is that of its statement, which is itself in a call if the calls are nested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Call {
    pub text: String,
    pub span: Option<Span>,
}

impl Design {
    /// The version in the header. A file without a header follows version 1.
    pub fn version(&self) -> Version {
        self.header
            .as_ref()
            .map_or(Version::V1, |header| header.version)
    }

    /// The form and the place of each part that only version 2 has.
    pub fn newer_parts(&self) -> impl Iterator<Item = (&'static str, Option<&Span>)> {
        self.items.iter().flat_map(|item| match item {
            Item::Line(_) => Vec::new(),
            Item::Instance(instance) => (instance.statements.iter())
                .filter_map(|statement| match statement {
                    InstanceStatement::Line(_) => None,
                    InstanceStatement::Setting(setting) => {
                        Some(("SETTING = VALUE", setting.span.as_ref()))
                    }
                    InstanceStatement::Lut(lut) => {
                        Some(("LUT.OUTPUT = FUNCTION", lut.span.as_ref()))
                    }
                })
                .collect(),
            Item::Net(net) => (net.statements.iter())
                .filter(|statement| matches!(statement.kind, Some(NetStatementKind::Route(_))))
                .map(|statement| ("START -> STEP", statement.span.as_ref()))
                .collect(),
            Item::Prohibit(prohibit) => vec![("prohibit(...)", prohibit.span.as_ref())],
        })
    }
}

impl From<Line> for LineStatement {
    fn from(line: Line) -> Self {
        Self { line, span: None }
    }
}

macro_rules! equality_without_place {
    ($($type:ident { $($field:ident),+ } $($place:ident)+;)+) => {$(
        impl PartialEq for $type {
            fn eq(&self, other: &Self) -> bool {
                let Self { $($field,)+ $($place: _,)+ } = self;
                $(*$field == other.$field)&&+
            }
        }

        impl Eq for $type {}
    )+};
}

equality_without_place! {
    Header { version, name, part, version_comment, design_comment } span;
    LineStatement { line } span;
    Instance { name, kind, site, comment, statements, closing_comment } span;
    Setting { name, value, annotations, comment } span;
    Lut { name, output, function, annotations, comment } span;
    Net { name, constant, comment, statements, closing_comment } span;
    NetStatement { kind, comment } span;
    Prohibit { kind } span;
    Design { header, items } files calls;
}
