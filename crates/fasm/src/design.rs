use crate::error::ValidationError;
use crate::model::{Line, Value, ValueFormat};
use std::ops::Range;

/// A version of the FASM++ language.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum Version {
    V1,
    V2,
}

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

/// The language version of a file, the design's name and the part it targets.
/// `version_comment` is the text after a `#` on the `fasmpp` line, and `design_comment` the
/// one on the `design` line.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Header {
    pub version: Version,
    pub name: String,
    pub part: String,
    pub version_comment: Option<String>,
    pub design_comment: Option<String>,
}

/// A line of plain FASM. Its span covers the whole line.
///
/// `span`, here and below, is `None` for a statement built in code. Equality ignores it.
#[derive(Debug, Clone)]
pub struct LineStatement {
    pub line: Line,
    pub span: Option<Span>,
}

/// A site in use. `comment`, here and below, is the text after a `#` on the same line.
/// `closing_comment` is the one after the `}`.
#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub site_type: String,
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

/// `attr NAME = VALUE`, a setting of a site.
#[derive(Debug, Clone)]
pub struct Setting {
    pub name: String,
    pub value: SettingValue,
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

    pub fn value(&self) -> &Value {
        &self.value
    }

    pub fn width(&self) -> Option<u64> {
        self.width
    }
}

/// `lut NAME OUTPUT = FUNCTION`, the equation of one LUT output.
#[derive(Debug, Clone)]
pub struct Lut {
    pub name: String,
    pub output: String,
    pub function: Expression,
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

/// A pin of an instance.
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

/// A routed net. `constant` is set when tie-off sites drive it.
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

/// `route START -> STEP -> STEP`, a path through the fabric with at least one step.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Route {
    pub start: RouteStart,
    pub steps: Vec<Step>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RouteStart {
    Pin(Pin),
    Wire(WireName),
    Constant(Constant),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    Pin(Pin),
    /// Without a `tile`, the wire is in the tile of the last wire before it.
    Wire {
        tile: Option<String>,
        wire: String,
    },
    /// A path through the inside of `site`, from its pin `entry` to its pin `exit`.
    Through {
        site: String,
        entry: String,
        exit: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Line(LineStatement),
    Instance(Instance),
    Net(Net),
}

/// A FASM++ file. A plain FASM file has no header and holds only lines.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Design {
    pub header: Option<Header>,
    pub items: Vec<Item>,
}

impl Design {
    /// The version in the header. A file without a header follows version 1.
    pub fn version(&self) -> Version {
        self.header
            .as_ref()
            .map_or(Version::V1, |header| header.version)
    }
}

impl From<Line> for LineStatement {
    fn from(line: Line) -> Self {
        Self { line, span: None }
    }
}

macro_rules! equality_without_span {
    ($($type:ident { $($field:ident),+ })+) => {$(
        impl PartialEq for $type {
            fn eq(&self, other: &Self) -> bool {
                let Self { $($field,)+ span: _ } = self;
                $(*$field == other.$field)&&+
            }
        }

        impl Eq for $type {}
    )+};
}

equality_without_span! {
    LineStatement { line }
    Instance { name, site_type, site, comment, statements, closing_comment }
    Setting { name, value, comment }
    Lut { name, output, function, comment }
    Net { name, constant, comment, statements, closing_comment }
    NetStatement { kind, comment }
}
