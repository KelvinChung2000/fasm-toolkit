use super::offset::Offset;
use crate::fault::{Code, Location, located};
use fasm::language::BinaryOperator;
use fasm::{ValidationError, WireName};
use std::fmt::{self, Display, Formatter};
use thiserror::Error;

/// The most calls that can be open at one time.
pub(super) const MOST_CALLS: usize = 256;
/// The most numbers in a range.
pub(super) const MOST_NUMBERS: u64 = 1 << 24;
/// The most steps after the first name of a target.
pub(super) const MOST_STEPS: usize = 256;
/// The most lists and instances around a value.
pub(super) const MOST_DEPTH: u32 = 1 << 16;
/// The most steps of the loops and calls of a program. A turn, a call and each statement in
/// them is one step, and a path is some more.
pub(super) const MOST_WORK: u64 = 1 << 24;
/// The most names that a fault lists.
const MOST_NAMES: usize = 16;

/// The part of a program that a value has the wrong type for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Role {
    Parameter { function: String, name: String },
    Result { function: String },
    Condition,
    Loop,
    Index,
    Offset,
    Left(BinaryOperator),
    Right(BinaryOperator),
    Not,
    Negate,
    Indexed,
    Called,
    Placed,
    Generics,
    Configured,
    Field { name: String },
    Wire { name: String },
    PathItem,
    LutFunction,
    Setting { name: String },
    Feature { name: String },
    Prohibited,
}

impl Display for Role {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Parameter { function, name } => {
                write!(f, "parameter `{name}` of `{function}` needs")
            }
            Self::Result { function } => write!(f, "`{function}` must return"),
            Self::Condition => f.write_str("the condition of an `if` needs"),
            Self::Loop => f.write_str("a `for` needs"),
            Self::Index => f.write_str("an index needs"),
            Self::Offset => f.write_str("a number of an offset needs"),
            Self::Left(operator) => write!(f, "the left side of `{operator}` needs"),
            Self::Right(operator) => write!(f, "the right side of `{operator}` needs"),
            Self::Not => f.write_str("`~` needs"),
            Self::Negate => f.write_str("a sign needs"),
            Self::Indexed => f.write_str("`[ ]` needs"),
            Self::Placed => f.write_str("a placement at each Bel needs"),
            Self::Called => f.write_str("a call needs"),
            Self::Generics => f.write_str("`< >` needs"),
            Self::Configured => f.write_str("`{ }` configures"),
            Self::Field { name } => write!(f, "{} needs", Code(&format!(".{name}"))),
            Self::Wire { name } => write!(f, "{} needs", Code(&format!("/{name}"))),
            Self::PathItem => f.write_str("a step of a path needs"),
            Self::LutFunction => f.write_str("the function of a LUT needs"),
            Self::Setting { name } => write!(f, "setting {name} needs"),
            Self::Feature { name } => write!(f, "feature {name} needs"),
            Self::Prohibited => f.write_str("`prohibit` needs"),
        }
    }
}

/// What a name of the program stands for in hardware.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Hardware {
    Cell,
    Net,
}

impl Display for Hardware {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Cell => "cell",
            Self::Net => "net",
        })
    }
}

/// What a name that a program cannot define already stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Owner {
    Library,
    Tile,
    Bel,
}

impl Display for Owner {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Library => "a function of the library",
            Self::Tile => "a tile of the device",
            Self::Bel => "a Bel of the device",
        })
    }
}

/// What else a name stands for at the place where it is used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Meaning {
    Wire(WireName),
    Option { setting: String },
    LutInput { lut: String },
}

impl Display for Meaning {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        match self {
            Self::Wire(wire) => write!(f, "wire {wire}. Write `{wire}` for the wire"),
            Self::Option { setting } => {
                write!(
                    f,
                    "an option of {setting}. Write the option in double quotes"
                )
            }
            Self::LutInput { lut } => write!(f, "an input of {lut}. Rename the value"),
        }
    }
}

/// A part of the device that belongs to a Bel or a tile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Bel,
    Pin,
}

fn closest(similar: &Option<String>, otherwise: &str) -> String {
    match similar {
        Some(similar) => format!("The closest one is `{similar}`"),
        None => otherwise.to_owned(),
    }
}

fn names(known: &[String], none: &str) -> String {
    let quoted = |names: &[String]| {
        let names: Vec<_> = names.iter().map(|name| format!("`{name}`")).collect();
        names.join(", ")
    };
    match known {
        [] => none.to_owned(),
        [only] => format!("It has only `{only}`"),
        _ if known.len() > MOST_NAMES => {
            let others = known.len() - MOST_NAMES;
            format!(
                "It has {} and {others} others",
                quoted(&known[..MOST_NAMES])
            )
        }
        [others @ .., last] => format!("It has {} and `{last}`", quoted(others)),
    }
}

fn counted(count: usize) -> String {
    match count {
        1 => "1 argument".to_owned(),
        _ => format!("{count} arguments"),
    }
}

fn in_brackets(list: &str) -> String {
    match list {
        "" => String::new(),
        _ => format!(" ({list})"),
    }
}

/// One fault of a program that its evaluation finds.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ProgramFault {
    #[error("no name is called `{name}`. {}", closest(.similar, "Define it above this line"))]
    UnknownName {
        name: String,
        similar: Option<String>,
    },
    #[error("{} already has a value{}. Choose another name", Code(.name), located(.other))]
    NameTwice {
        name: String,
        other: Option<Location>,
    },
    #[error("`{name}` is {owner}, so it cannot get a value. Choose another name")]
    TakenName { name: String, owner: Owner },
    #[error("{role} {expected}, but this is {found}")]
    WrongType {
        role: Role,
        expected: String,
        found: String,
    },
    #[error(
        "`{operator}` cannot compare lists, nets, macros and instances. Compare two values of one \
         type, which is Int, Bool, Str, Bits, Loc, Bel, Wire, Pip or Pin"
    )]
    NotComparable { operator: BinaryOperator },
    #[error("`{operator}` compares two values of one type, but these are {left} and {right}")]
    DifferentTypes {
        operator: BinaryOperator,
        left: String,
        right: String,
    },
    #[error(
        "`{function}` takes {}{}, but this call has {found}",
        counted(*.expected),
        in_brackets(.parameters)
    )]
    WrongCount {
        function: String,
        expected: usize,
        parameters: String,
        found: usize,
    },
    #[error(
        "macro `{function}` takes {} in `< >`{}, but this one has {found}",
        counted(*.expected),
        in_brackets(.parameters)
    )]
    WrongGenerics {
        function: String,
        expected: usize,
        parameters: String,
        found: usize,
    },
    #[error(
        "{} is a function, not a value. Call it, as in {}",
        Code(.name),
        Code(&format!("{name}(...)"))
    )]
    FunctionAsValue { name: String },
    #[error(
        "{} is an imported file, not a value. Name a part of it, as in {}",
        Code(.name),
        Code(&format!("{name}.part"))
    )]
    ImportAsValue { name: String },
    #[error("{owner} has no name `{name}`. {}", names(.known, "It has no names"))]
    UnknownField {
        owner: String,
        name: String,
        known: Vec<String>,
    },
    #[error("{owner} has no {} `{name}`. {}", match .part { Part::Bel => "Bel", Part::Pin => "pin" }, names(.known, "It has none"))]
    UnknownPart {
        owner: String,
        part: Part,
        name: String,
        known: Vec<String>,
    },
    #[error(
        "tile {tile} has no wire `{name}`. {}",
        closest(.similar, "Correct the name, or choose another tile")
    )]
    UnknownWire {
        tile: String,
        name: String,
        similar: Option<String>,
    },
    #[error("{} has no item {index}. {}", Code(.list), match .count {
        0 => "It has no items".to_owned(),
        count => format!("Its items are 0 to {}", count - 1),
    })]
    UnknownItem {
        list: String,
        index: i64,
        count: u64,
    },
    #[error(
        "{} is not a list, because its names are not the numbers from 0 on without a gap. Name \
         one of its parts",
        Code(.name)
    )]
    NotAList { name: String },
    #[error("the result of `{operation}` does not fit in 64 bits. Use smaller numbers")]
    Overflow { operation: String },
    #[error("the second number of `{function}` is 0. Use another one")]
    DivisionByZero { function: String },
    #[error("the range has {count} numbers, but a range has at most {MOST_NUMBERS}. Split it")]
    LongRange { count: u64 },
    #[error(
        "this call is inside {MOST_CALLS} others, which is the limit. End the recursion with an \
         `if`"
    )]
    DeepCalls,
    #[error(
        "the loops and calls take more than {MOST_WORK} steps, which is the limit. Use shorter \
         ranges, or end a recursion earlier"
    )]
    LongRun,
    #[error("this value is inside {MOST_DEPTH} lists and instances, which is the limit. Use fewer")]
    DeepValue,
    #[error("the name has more than {MOST_STEPS} parts after the first one. Use a shorter one")]
    LongName,
    #[error("a `{keyword}` is only possible at file level. Move it out of the block")]
    NestedDefinition { keyword: &'static str },
    #[error("a `return` is only possible in a `fn`. Give the value a name in place of it")]
    ReturnOutsideFunction,
    #[error("`{function}` ends without a `return`. Add one")]
    NoReturn { function: String },
    #[error("a `fn` only computes a value, so {statement} is not possible. Use a `macro`")]
    HardwareInFunction { statement: &'static str },
    #[error(
        "an instance of macro {} needs a name. Write {}",
        Code(.name),
        Code(&format!("NAME = {name}(...)"))
    )]
    UnnamedInstance { name: String },
    #[error(
        "the result of {} is not used. Write {}",
        Code(.function),
        Code(&format!("NAME = {function}(...)"))
    )]
    UnusedResult { function: String },
    #[error("`{function}` gives no value. Write the call on a line of its own")]
    NoResult { function: String },
    #[error(
        "Bel {bel} has no setting, LUT output or feature `{name}`. {}",
        closest(.similar, &names(.known, "It has none"))
    )]
    UnknownEntry {
        bel: String,
        name: String,
        similar: Option<String>,
        /// The settings, then the LUT outputs, then the other features.
        known: Vec<String>,
    },
    #[error("Bel {bel} is already configured{}. Put all its entries there", located(.other))]
    ConfiguredTwice {
        bel: String,
        other: Option<Location>,
    },
    #[error(
        "`{name}` is already the name of another {kind}{}. {}",
        located(.other),
        .in_loop.as_ref().map_or_else(
            || "Choose another name".to_owned(),
            |name| format!("In a loop, write {}", Code(name)),
        )
    )]
    SharedName {
        kind: Hardware,
        name: String,
        other: Option<Location>,
        /// The target with the index of the loop, if the name is given in one.
        in_loop: Option<String>,
    },
    #[error("this net is already called `{other}`{}. Remove the name `{name}`", located(.place))]
    TwoNetNames {
        name: String,
        other: String,
        place: Option<Location>,
    },
    #[error("this net starts at {first} and at {second}. Make a net for each of them")]
    TwoDrivers { first: String, second: String },
    #[error(
        "no net reaches wire {wire}, where this path starts. Start it at a pin, or write a path \
         to that wire"
    )]
    NoNetAtWire { wire: WireName },
    #[error("`{name}` is a value and also {other}")]
    AmbiguousName { name: String, other: Meaning },
    #[error(
        "the net at the start of this path is outside the macro, which is evaluated alone here. \
         Start the path at a pin or a wire"
    )]
    OuterNet,
    #[error("only the last step of a path can be a list. Write a path for each item")]
    ListInsidePath,
    #[error("the path ends at a list without items. Remove it, or add an item")]
    EmptyEnd,
    #[error("a constant can only start a path. Write a path from it for this part")]
    ConstantInsidePath,
    #[error("a path as an argument is one PIP inside a tile. Make a net for a longer path")]
    PathArgument,
    #[error("`{name}` is not a tile of the device, so this line is not a FASM feature. Correct it")]
    NotAFeature { name: String },
    #[error("`{name}` is a tile, so this line must be a FASM feature with a number as its value")]
    NotAFeatureValue { name: String },
    #[error(
        "the grid has only {found} more {site_type} from {bel} in the direction of {offset}. Start \
         at another Bel, or use a smaller offset"
    )]
    TooFewBels {
        bel: String,
        site_type: String,
        offset: Offset,
        found: u64,
    },
    #[error(
        "`~+` goes along the columns or along the rows, but {offset} does both. Write one `~+` for \
         each"
    )]
    TwoDirections { offset: Offset },
    #[error(
        "{from} moved by {offset} is at column {column} and row {row}, but the grid of the device \
         has columns 0 to {} and rows 0 to {}. Use another offset",
        .last[0],
        .last[1]
    )]
    OutsideDevice {
        from: String,
        offset: Offset,
        column: i128,
        row: i128,
        last: [i32; 2],
    },
    #[error(
        "{bel} moved by {offset} is in tile {tile}, which has no {site_type} at the same place. \
         Use another offset"
    )]
    NoBelAtOffset {
        bel: String,
        site_type: String,
        offset: Offset,
        tile: String,
    },
    #[error("{0}")]
    Invalid(#[from] ValidationError),
    #[error(
        "{name:?} cannot be a name in FASM++ 2, because it is empty or has a backtick or a line \
         end. Change it"
    )]
    NoName { name: String },
    #[error("{part} has no text in FASM++ 2. {way_out}")]
    NoText {
        part: &'static str,
        way_out: &'static str,
    },
}

impl ProgramFault {
    pub(crate) fn code(&self) -> &'static str {
        match self {
            Self::UnknownName { .. } => "unknown-name",
            Self::NameTwice { .. } => "name-twice",
            Self::TakenName { .. } => "taken-name",
            Self::WrongType { .. } => "wrong-type",
            Self::NotComparable { .. } => "not-comparable",
            Self::DifferentTypes { .. } => "different-types",
            Self::WrongCount { .. } => "wrong-count",
            Self::WrongGenerics { .. } => "wrong-generics",
            Self::FunctionAsValue { .. } => "function-as-value",
            Self::ImportAsValue { .. } => "import-as-value",
            Self::UnknownField { .. } => "unknown-field",
            Self::UnknownPart {
                part: Part::Bel, ..
            } => "unknown-site",
            Self::UnknownPart {
                part: Part::Pin, ..
            } => "unknown-pin",
            Self::UnknownWire { .. } => "unknown-wire",
            Self::UnknownItem { .. } => "unknown-item",
            Self::NotAList { .. } => "not-a-list",
            Self::Overflow { .. } => "overflow",
            Self::DivisionByZero { .. } => "division-by-zero",
            Self::LongRange { .. } => "long-range",
            Self::DeepCalls => "deep-calls",
            Self::LongRun => "long-run",
            Self::DeepValue => "deep-value",
            Self::LongName => "long-name",
            Self::NestedDefinition { .. } => "nested-definition",
            Self::ReturnOutsideFunction => "return-outside-function",
            Self::NoReturn { .. } => "no-return",
            Self::HardwareInFunction { .. } => "hardware-in-function",
            Self::UnnamedInstance { .. } => "unnamed-instance",
            Self::UnusedResult { .. } => "unused-result",
            Self::NoResult { .. } => "no-result",
            Self::UnknownEntry { .. } => "unknown-entry",
            Self::ConfiguredTwice { .. } => "configured-twice",
            Self::SharedName { .. } => "shared-name",
            Self::TwoNetNames { .. } => "two-net-names",
            Self::TwoDrivers { .. } => "two-drivers",
            Self::NoNetAtWire { .. } => "no-net-at-wire",
            Self::AmbiguousName { .. } => "ambiguous-name",
            Self::OuterNet => "outer-net",
            Self::ListInsidePath => "list-inside-path",
            Self::EmptyEnd => "empty-end",
            Self::ConstantInsidePath => "constant-inside-path",
            Self::PathArgument => "path-argument",
            Self::NotAFeature { .. } => "not-a-feature",
            Self::NotAFeatureValue { .. } => "not-a-feature-value",
            Self::TooFewBels { .. } => "too-few-bels",
            Self::TwoDirections { .. } => "two-directions",
            Self::OutsideDevice { .. } => "outside-device",
            Self::NoBelAtOffset { .. } => "no-bel-at-offset",
            Self::Invalid(_) => "invalid-feature",
            Self::NoName { .. } => "no-name",
            Self::NoText { .. } => "no-text",
        }
    }
}

/// The name in `known` that differs least from `name`, if that is less than one third of it.
pub(super) fn closest_name<'n>(
    name: &str,
    known: impl IntoIterator<Item = &'n str>,
) -> Option<String> {
    let name = name.as_bytes();
    let mut row = Vec::new();
    let mut most = name.len() / 3;
    let mut closest = None;
    for other in known {
        if other.len().abs_diff(name.len()) > most {
            continue;
        }
        let distance = distance(name, other.as_bytes(), &mut row);
        if distance <= most && (distance < most || closest.is_none()) {
            most = distance;
            closest = Some(other);
        }
    }
    closest.map(str::to_owned)
}

/// The least number of characters to insert, remove or change between two names. `row` is only
/// kept for its memory.
fn distance(left: &[u8], right: &[u8], row: &mut Vec<usize>) -> usize {
    row.clear();
    row.extend(0..=right.len());
    for (line, one) in (1..).zip(left) {
        let mut diagonal = std::mem::replace(&mut row[0], line);
        for (column, other) in (1..).zip(right) {
            let changed = diagonal + usize::from(one != other);
            diagonal = row[column];
            row[column] = changed.min(diagonal + 1).min(row[column - 1] + 1);
        }
    }
    row[right.len()]
}
