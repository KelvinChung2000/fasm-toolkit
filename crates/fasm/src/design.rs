use crate::error::ValidationError;
use crate::model::{Annotation, Line, Value, ValueFormat};
use std::iter;
use std::num::NonZeroU32;
use std::ops::Range;
use std::path::{Path, PathBuf};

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

/// The place of a copy in [`Design::copies`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct CopyId(NonZeroU32);

/// Where a statement sits in its text. `line` counts from one, and is 0 in a copy of a macro
/// that is built in code. `bytes` is known when the statement was parsed from that text. `via`
/// is the copy of a macro that it is part of.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Span {
    pub line: u32,
    pub bytes: Option<Range<u32>>,
    pub file: FileId,
    pub via: Option<CopyId>,
}

impl CopyId {
    /// The ID of `Design::copies[index]`.
    pub fn new(index: usize) -> Self {
        let number = u32::try_from(index + 1).ok().and_then(NonZeroU32::new);
        Self(number.expect("fewer copies than `u32::MAX`"))
    }

    pub fn index(self) -> usize {
        self.0.get() as usize - 1
    }
}

impl Span {
    /// The part of `text` that the span covers, if its `bytes` are known.
    pub fn of<'t>(&self, text: &'t str) -> Option<&'t str> {
        (self.bytes.as_ref()).map(|bytes| &text[bytes.start as usize..bytes.end as usize])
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

/// `inst NAME = KIND(PLACE)`, a site in use or the copies of a macro. `kind` is the name of the
/// site type or the macro, as its file writes it. A copy has no `statements`.
///
/// `comment`, here and below, is the text after a `#` on the same line. `closing_comment` is
/// the one after the `}`.
#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub kind: String,
    pub place: Place,
    pub comment: Option<String>,
    pub statements: Vec<InstanceStatement>,
    pub closing_comment: Option<String>,
    pub span: Option<Span>,
}

/// Where an instance is. Version 1 has one site only.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Place {
    Site(String),
    /// `[SITE, SITE]`, one copy of a macro for each site.
    Sites(Vec<String>),
    Steps(Steps),
}

/// `<up: 2>(START)`, or `<4, up: 2>(START)` for `count` copies of a macro, of which the first is
/// at the start. A step counts sites like the one of `start` along its row or column. `start` is
/// a site, or an instance or a copy above in the same file or macro, as its file writes it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Steps {
    pub count: Option<NonZeroU32>,
    pub direction: Direction,
    pub distance: NonZeroU32,
    pub start: String,
}

/// A direction in the grid of tiles. `Up` goes to the smaller rows, `Left` to the smaller columns.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Direction {
    Up,
    Down,
    Left,
    Right,
}

impl Direction {
    pub const ALL: [Self; 4] = [Self::Up, Self::Down, Self::Left, Self::Right];

    pub fn keyword(self) -> &'static str {
        match self {
            Self::Up => "up",
            Self::Down => "down",
            Self::Left => "left",
            Self::Right => "right",
        }
    }
}

/// A statement of an instance. A line names its feature without the site's prefix.
/// Version 1 has lines only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstanceStatement {
    Line(LineStatement),
    Setting(Setting),
    Lut(Lut),
}

/// `NAME: VALUE`, a setting of a site.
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

/// `INSTANCE.NAME`, a pin of an instance or a port of a copy.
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
/// a route can say it too. Only a net of a macro has a `port`.
#[derive(Debug, Clone)]
pub struct Net {
    pub name: String,
    pub constant: Option<Constant>,
    pub port: Option<Port>,
    pub comment: Option<String>,
    pub statements: Vec<NetStatement>,
    pub closing_comment: Option<String>,
    pub span: Option<Span>,
}

/// `port NAME = PLACE`, where nets outside a macro join a net of the macro.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Port {
    pub name: String,
    pub at: PortPlace,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum PortPlace {
    Wire(WireName),
    Pin(Pin),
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    Pin(Pin),
    /// Without a `tile`, the wire is in the tile of the last wire before it.
    Wire {
        tile: Option<String>,
        wire: String,
    },
    /// `SITE(ENTRY -> EXIT)`, a path through the inside of `site`.
    Through {
        site: String,
        entry: String,
        exit: String,
    },
    /// `[END, END]`, a path to each end. It can only be the last step.
    Ends(Vec<RouteEnd>),
}

/// Where the paths of [`Step::Ends`] go.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum RouteEnd {
    Pin(Pin),
    /// `ARRAY[*].PORT`, the port of each copy. The `instance` of the pin is the array.
    EveryCopy(Pin),
}

impl RouteEnd {
    pub(crate) fn pin_mut(&mut self) -> &mut Pin {
        match self {
            Self::Pin(pin) | Self::EveryCopy(pin) => pin,
        }
    }
}

/// `import PATH as PREFIX`. `path` is relative to the file with the statement. `imported` is
/// `None` until [`load_design`](crate::load_design) reads that file.
#[derive(Debug, Clone)]
pub struct Import {
    pub path: String,
    pub prefix: Option<String>,
    pub comment: Option<String>,
    pub imported: Option<Box<Imported>>,
    pub span: Option<Span>,
}

/// Instances and nets to copy. A copy moves by the distance between the first site of the
/// instance `anchor` and its new site. The text names the anchor if there are several instances.
#[derive(Debug, Clone)]
pub struct Macro {
    pub name: String,
    pub anchor: String,
    pub comment: Option<String>,
    pub items: Vec<MacroItem>,
    pub closing_comment: Option<String>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MacroItem {
    Instance(Instance),
    Net(Net),
    Chain(Chain),
    Comment(Comment),
}

/// A comment on its own line. `text` is the part after the `#`.
#[derive(Debug, Clone)]
pub struct Comment {
    pub text: String,
    pub span: Option<Span>,
}

/// `chain ARRAY.FROM -> ARRAY.TO`. Joins the ports `from` of each copy to the ports `to` of the
/// next copy. The text has the same number of ports on both sides.
#[derive(Debug, Clone)]
pub struct Chain {
    pub array: String,
    pub from: PortSlice,
    pub to: PortSlice,
    pub comment: Option<String>,
    pub span: Option<Span>,
}

/// `NAME`, or `NAME[3:1]` for the ports `NAME[3]`, `NAME[2]` and `NAME[1]`. `range` has the
/// first and the last index, and may count up or down.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PortSlice {
    pub name: String,
    pub range: Option<(u32, u32)>,
}

impl PortSlice {
    /// The names of the ports, in the order of the text.
    pub fn ports(&self) -> impl Iterator<Item = String> {
        let scalar = self.range.is_none().then(|| self.name.clone());
        let bits = self.range.into_iter().flat_map(|(first, last)| {
            (0..=first.abs_diff(last)).map(move |offset| match first <= last {
                true => first + offset,
                false => first - offset,
            })
        });
        (scalar.into_iter()).chain(bits.map(|index| format!("{}[{index}]", self.name)))
    }

    pub fn port_count(&self) -> u64 {
        (self.range).map_or(1, |(first, last)| u64::from(first.abs_diff(last)) + 1)
    }
}

/// `reserve`, a part of the device that the nets and instances of its file stay out of.
#[derive(Debug, Clone)]
pub struct Reserve {
    pub kind: ReserveKind,
    pub comment: Option<String>,
    pub span: Option<Span>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum ReserveKind {
    Site(String),
    Wire(WireName),
    /// The tiles between two corners. The wires in `except` stay free in each of them.
    Region {
        from: String,
        to: String,
        except: Vec<String>,
    },
}

/// Version 1 has only lines, instances and nets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Item {
    Line(LineStatement),
    Instance(Instance),
    Net(Net),
    Import(Import),
    Macro(Macro),
    Chain(Chain),
    Reserve(Reserve),
}

/// A FASM++ file. A plain FASM file has no header and holds only lines.
///
/// Spans refer to `files`, the main file first and empty for a text without a path, and to
/// `copies`. Equality ignores both. An item of an imported file is in its [`Import`].
#[derive(Debug, Clone, Default)]
pub struct Design {
    pub header: Option<Header>,
    pub items: Vec<Item>,
    pub files: Vec<PathBuf>,
    pub copies: Vec<PlacedCopy>,
}

/// A copy of a macro whose parts are written out. `span` is its `inst` statement, which is
/// itself in a copy if the macros are nested.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlacedCopy {
    pub name: String,
    pub span: Option<Span>,
}

/// What an `import` adds to a design. The names of the instances, nets and macros in `items`
/// start with `prefix`, which has those of the imports around it too. There are no items if the
/// file is already there with the same prefix.
#[derive(Debug, Clone)]
pub struct Imported {
    pub header: Header,
    pub items: Vec<Item>,
    pub file: FileId,
    pub prefix: String,
}

impl Design {
    /// The version in the header. A file without a header follows version 1.
    pub fn version(&self) -> Version {
        self.header
            .as_ref()
            .map_or(Version::V1, |header| header.version)
    }

    /// The path of `file`, or `None` for a text without a path.
    pub fn path(&self, file: FileId) -> Option<&Path> {
        self.files.get(file.0 as usize).map(PathBuf::as_path)
    }

    /// The items of the design and of every file that it imports, those of a file after its
    /// `import`.
    pub fn all_items(&self) -> impl Iterator<Item = &Item> {
        self.items_by_file().map(|(_, item)| item)
    }

    /// [`all_items`](Self::all_items), each with the imported file that has it, or `None` for
    /// the main file.
    pub fn items_by_file(&self) -> impl Iterator<Item = (Option<&Imported>, &Item)> {
        items_from(None, &self.items)
    }
}

impl Imported {
    /// The items of the file and of every file that it imports, those of a file after its
    /// `import`.
    pub fn all_items(&self) -> impl Iterator<Item = &Item> {
        items_from(Some(self), &self.items).map(|(_, item)| item)
    }
}

fn items_from<'d>(
    file: Option<&'d Imported>,
    items: &'d [Item],
) -> impl Iterator<Item = (Option<&'d Imported>, &'d Item)> {
    let mut open = vec![(file, items.iter())];
    iter::from_fn(move || {
        while let Some((file, items)) = open.last_mut() {
            let Some(item) = items.next() else {
                open.pop();
                continue;
            };
            let file = *file;
            if let Item::Import(import) = item {
                let imported = import.imported.as_deref();
                open.extend(imported.map(|file| (Some(file), file.items.iter())));
            }
            return Some((file, item));
        }
        None
    })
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
    Instance { name, kind, place, comment, statements, closing_comment } span;
    Setting { name, value, annotations, comment } span;
    Lut { name, output, function, annotations, comment } span;
    Net { name, constant, port, comment, statements, closing_comment } span;
    NetStatement { kind, comment } span;
    Import { path, prefix, comment, imported } span;
    Macro { name, anchor, comment, items, closing_comment } span;
    Comment { text } span;
    Chain { array, from, to, comment } span;
    Reserve { kind, comment } span;
    Design { header, items } files copies;
    Imported { header, items, prefix } file;
}
