use super::library::LibraryFunction;
use super::offset::Offset;
use super::scopes::{Group, Scope};
use crate::device::PinId;
use crate::fault::Spelled;
use crate::{Device, PipId, SiteId, TileId, WireId};
use fasm::language::{Function, Macro, Type};
use fasm::{Number, SettingValue};
use std::fmt::{self, Display, Formatter};
use std::ops::{Range, RangeInclusive};
use std::rc::Rc;

/// The most items of a list in the text of its value.
const MOST_ITEMS: usize = 4;

/// The place of an imported file, under one name, in the files that a program evaluates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct ModuleId(pub(super) usize);

/// The number of a statement with paths, counted in the order of the evaluation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct NetId(pub(super) usize);

/// A value of a program. The last three only occur inside an expression.
#[derive(Debug, Clone)]
pub(super) enum Value<'a> {
    Int(i64),
    Bool(bool),
    Str(Rc<str>),
    /// A FASM value, such as `16'hFF`.
    Bits(&'a Number),
    Loc(TileId),
    Offset(Offset),
    Bel(SiteId),
    Wire(WireId),
    Pip(PipId),
    Pin(PinId),
    Net(NetId),
    Macro(Rc<MacroValue<'a>>),
    Instance(Rc<Instance<'a>>),
    List(Rc<List<'a>>),
    Group(Rc<Group<'a>>),
    Function(Callable<'a>),
    Import(ModuleId),
}

/// A macro with its `< >` arguments, or without any before it gets them.
#[derive(Debug)]
pub(super) struct MacroValue<'a> {
    pub(super) source: &'a Macro,
    pub(super) module: ModuleId,
    pub(super) generics: Vec<Value<'a>>,
    pub(super) depth: u32,
}

/// What a call of a macro gives.
#[derive(Debug)]
pub(super) struct Instance<'a> {
    pub(super) name: Rc<str>,
    pub(super) names: Scope<'a>,
    pub(super) depth: u32,
}

#[derive(Debug, Clone, Copy)]
pub(super) enum Callable<'a> {
    Library(&'static LibraryFunction),
    Program {
        source: &'a Function,
        module: ModuleId,
    },
}

#[derive(Debug)]
pub(super) enum List<'a> {
    Range(Range<i64>),
    Items { values: Vec<Value<'a>>, depth: u32 },
    Region(Region),
}

/// The parts of one kind, or of every kind, in the tiles between two corners.
#[derive(Debug, Clone)]
pub(super) struct Region {
    pub(super) corners: [TileId; 2],
    pub(super) part: Option<Kind>,
}

/// The type of a value or of a parameter of the library.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Int,
    Bool,
    Str,
    Bits,
    Loc,
    Offset,
    Bel,
    Wire,
    Pip,
    Pin,
    Net,
    Macro,
    Instance,
    /// A list of items of these types.
    List(&'static [Kind]),
}

/// The types of the parts of a tile.
pub(super) const PARTS: &[Kind] = &[Kind::Bel, Kind::Wire, Kind::Pip];

/// `Loc | Bel`, for types that a parameter of the library accepts.
pub(super) struct AnyOf(pub(super) &'static [Kind]);

impl Display for AnyOf {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        for (index, kind) in self.0.iter().enumerate() {
            if index > 0 {
                f.write_str(" | ")?;
            }
            kind.fmt(f)?;
        }
        Ok(())
    }
}

impl Display for Kind {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Int => "Int",
            Self::Bool => "Bool",
            Self::Str => "Str",
            Self::Bits => "Bits",
            Self::Loc => "Loc",
            Self::Offset => "Offset",
            Self::Bel => "Bel",
            Self::Wire => "Wire",
            Self::Pip => "Pip",
            Self::Pin => "Pin",
            Self::Net => "Net",
            Self::Macro => "Macro",
            Self::Instance => "Instance",
            Self::List([]) => "List",
            Self::List(items) => return write!(f, "List<{}>", AnyOf(items)),
        })
    }
}

/// The depth of a value that has `parts`.
pub(super) fn depth_of(parts: &[Value<'_>]) -> u32 {
    1 + parts.iter().map(Value::depth).max().unwrap_or(0)
}

impl<'a> From<Vec<Value<'a>>> for Value<'a> {
    fn from(values: Vec<Value<'a>>) -> Self {
        let depth = depth_of(&values);
        Self::List(Rc::new(List::Items { values, depth }))
    }
}

impl<'a> Value<'a> {
    /// How many lists, instances and macro arguments are inside each other.
    pub(super) fn depth(&self) -> u32 {
        match self {
            Self::List(list) => match &**list {
                List::Items { depth, .. } => *depth,
                List::Range(_) | List::Region(_) => 1,
            },
            Self::Macro(value) => value.depth,
            Self::Instance(instance) => instance.depth,
            Self::Group(group) => group.depth(),
            _ => 0,
        }
    }

    /// `None` for a value that only occurs inside an expression.
    pub(super) fn kind(&self) -> Option<Kind> {
        Some(match self {
            Self::Int(_) => Kind::Int,
            Self::Bool(_) => Kind::Bool,
            Self::Str(_) => Kind::Str,
            Self::Bits(_) => Kind::Bits,
            Self::Loc(_) => Kind::Loc,
            Self::Offset(_) => Kind::Offset,
            Self::Bel(_) => Kind::Bel,
            Self::Wire(_) => Kind::Wire,
            Self::Pip(_) => Kind::Pip,
            Self::Pin(_) => Kind::Pin,
            Self::Net(_) => Kind::Net,
            Self::Macro(_) => Kind::Macro,
            Self::Instance(_) => Kind::Instance,
            Self::List(_) => Kind::List(&[]),
            Self::Group(_) | Self::Function(_) | Self::Import(_) => return None,
        })
    }

    pub(super) fn has_type(&self, expected: &Type, device: &'a Device) -> bool {
        match (expected, self) {
            (Type::Int, Self::Int(_))
            | (Type::Bool, Self::Bool(_))
            | (Type::Str, Self::Str(_))
            | (Type::Bits, Self::Bits(_))
            | (Type::Loc, Self::Loc(_))
            | (Type::Offset, Self::Offset(_))
            | (Type::Bel(None), Self::Bel(_))
            | (Type::Wire, Self::Wire(_))
            | (Type::Pip, Self::Pip(_))
            | (Type::Pin, Self::Pin(_))
            | (Type::Net, Self::Net(_))
            | (Type::Macro, Self::Macro(_))
            | (Type::Instance, Self::Instance(_)) => true,
            (Type::Bel(Some(kind)), Self::Bel(site)) => device.site_type(*site) == kind.as_str(),
            (Type::List(item), Self::List(list)) => list.holds(item, device),
            _ => false,
        }
    }

    /// Whether a parameter of the library with these types takes the value.
    pub(super) fn fits(&self, kinds: &[Kind], device: &'a Device) -> bool {
        kinds.iter().any(|kind| match (kind, self) {
            (Kind::List([]), Self::List(_)) => true,
            (Kind::List(items), Self::List(list)) => match &**list {
                List::Region(Region { part: None, .. }) => {
                    PARTS.iter().all(|part| items.contains(part))
                }
                _ => list.values(device).all(|value| value.fits(items, device)),
            },
            _ => self.kind() == Some(*kind),
        })
    }

    /// The type, such as `Bel<LUT4>`.
    pub(super) fn type_text(&self, device: &Device) -> String {
        match self {
            Self::Bel(bel) => format!("Bel<{}>", device.site_type(*bel)),
            Self::Group(_) => "List".to_owned(),
            Self::Function(_) => "function".to_owned(),
            Self::Import(_) => "file".to_owned(),
            other => (other.kind().expect("every other value has a type")).to_string(),
        }
    }

    /// The value as a program writes it, or nothing for a value without a text.
    pub(super) fn text(&self, device: &'a Device) -> String {
        match self {
            Self::Int(int) => int.to_string(),
            Self::Bool(value) => value.to_string(),
            Self::Str(text) => format!("{text:?}"),
            Self::Bits(number) => SettingValue::Number((*number).clone()).to_string(),
            Self::Loc(tile) => device.tile_name(*tile).to_owned(),
            Self::Offset(offset) => offset.to_string(),
            Self::Bel(bel) => device.site_name(*bel).to_owned(),
            Self::Wire(wire) => device.wire_name(*wire).to_string(),
            Self::Pip(pip) => device.pip_name(*pip).text(fasm::Version::V2),
            Self::Pin(pin) => device.pin_text(*pin),
            Self::Macro(value) => value.text(device),
            Self::Instance(instance) => instance.name.to_string(),
            Self::List(list) => list.text(device),
            Self::Group(group) => group.items().map_or_else(String::new, |items| {
                let texts = items.map(|item| match &item.value {
                    Some(value) => value.text(device),
                    None => "?".to_owned(),
                });
                list_text(group.items.len(), texts)
            }),
            Self::Net(_) | Self::Function(_) | Self::Import(_) => String::new(),
        }
    }

    /// The value and its type, for a fault.
    pub(super) fn described(&self, device: &'a Device) -> String {
        match self {
            Self::Net(_) => "a Net".to_owned(),
            Self::Macro(value) => format!("the Macro {}", value.source.name.value),
            Self::Instance(instance) => format!("the Instance {}", Spelled(&instance.name)),
            Self::List(_) | Self::Group(_) => "a List".to_owned(),
            Self::Function(_) => "a function".to_owned(),
            Self::Import(_) => "an imported file".to_owned(),
            other => format!("the {} {}", other.type_text(device), other.text(device)),
        }
    }

    /// Whether a value of the same type can be the same.
    pub(super) fn is_comparable(&self) -> bool {
        self.same(self).is_some()
    }

    /// `None` for values that nothing compares.
    pub(super) fn same(&self, other: &Self) -> Option<bool> {
        Some(match (self, other) {
            (Self::Int(left), Self::Int(right)) => left == right,
            (Self::Bool(left), Self::Bool(right)) => left == right,
            (Self::Str(left), Self::Str(right)) => left == right,
            (Self::Bits(left), Self::Bits(right)) => left.value().bits == right.value().bits,
            (Self::Loc(left), Self::Loc(right)) => left == right,
            (Self::Offset(left), Self::Offset(right)) => left == right,
            (Self::Bel(left), Self::Bel(right)) => left == right,
            (Self::Wire(left), Self::Wire(right)) => left == right,
            (Self::Pip(left), Self::Pip(right)) => left == right,
            (Self::Pin(left), Self::Pin(right)) => left == right,
            _ => return None,
        })
    }
}

/// A list of the first of `texts`, which has `count` items in the program.
fn list_text(count: usize, texts: impl Iterator<Item = String>) -> String {
    let mut texts: Vec<_> = texts.take(MOST_ITEMS).collect();
    if count > MOST_ITEMS {
        texts.push(format!("... {count} items"));
    }
    format!("[{}]", texts.join(", "))
}

impl<'a> MacroValue<'a> {
    fn text(&self, device: &'a Device) -> String {
        let name = &self.source.name.value;
        match self.generics.as_slice() {
            [] => name.to_string(),
            values => {
                let values: Vec<_> = values.iter().map(|value| value.text(device)).collect();
                format!("{name}<{}>", values.join(", "))
            }
        }
    }
}

impl<'a> List<'a> {
    fn text(&self, device: &'a Device) -> String {
        match self {
            Self::Range(range) => format!("{}..{}", range.start, range.end),
            Self::Items { values, .. } => {
                list_text(values.len(), values.iter().map(|value| value.text(device)))
            }
            Self::Region(_) => format!("{} items", self.len(device)),
        }
    }

    fn holds(&self, item: &Type, device: &'a Device) -> bool {
        match self {
            Self::Range(range) => *item == Type::Int || range.is_empty(),
            Self::Items { values, .. } => values.iter().all(|value| value.has_type(item, device)),
            Self::Region(region) => match (region.part, item) {
                (Some(Kind::Bel), Type::Bel(None))
                | (Some(Kind::Wire), Type::Wire)
                | (Some(Kind::Pip), Type::Pip) => true,
                _ => (region.values(device)).all(|value| value.has_type(item, device)),
            },
        }
    }

    pub(super) fn len(&self, device: &'a Device) -> u64 {
        match self {
            Self::Range(range) => range.end.saturating_sub(range.start).max(0).unsigned_abs(),
            Self::Items { values, .. } => values.len() as u64,
            Self::Region(region) => region.values(device).count() as u64,
        }
    }

    /// The number of items that a function of the library reads.
    pub(super) fn steps(&self, device: &'a Device) -> usize {
        match self {
            Self::Range(_) => 0,
            Self::Items { values, .. } => values.len(),
            Self::Region(region) => region.values(device).count(),
        }
    }

    pub(super) fn item(&self, index: u64, device: &'a Device) -> Option<Value<'a>> {
        let place = usize::try_from(index).ok()?;
        match self {
            Self::Range(range) => {
                (index < self.len(device)).then(|| Value::Int(range.start + index as i64))
            }
            Self::Items { values, .. } => values.get(place).cloned(),
            Self::Region(region) => region.values(device).nth(place),
        }
    }

    pub(super) fn values<'l>(
        &'l self,
        device: &'a Device,
    ) -> Box<dyn Iterator<Item = Value<'a>> + 'l>
    where
        'a: 'l,
    {
        match self {
            Self::Range(range) => Box::new(range.clone().map(Value::Int)),
            Self::Items { values, .. } => Box::new(values.iter().cloned()),
            Self::Region(region) => Box::new(region.values(device)),
        }
    }
}

impl Region {
    fn sides(&self, device: &Device) -> [RangeInclusive<i32>; 2] {
        let [(column, row), (last_column, last_row)] =
            self.corners.map(|tile| device.grid_place(tile));
        let between = |one: i32, other: i32| one.min(other)..=one.max(other);
        [between(column, last_column), between(row, last_row)]
    }

    pub(super) fn values<'a>(
        &self,
        device: &'a Device,
    ) -> impl Iterator<Item = Value<'a>> + use<'a> {
        let part = self.part;
        let has = move |kind| part.is_none_or(|part| part == kind);
        let [columns, rows] = self.sides(device);
        rows.flat_map(move |row| columns.clone().map(move |column| (column, row)))
            .filter_map(|(column, row)| device.tile_at(column, row))
            .flat_map(move |tile| {
                let bels = has(Kind::Bel).then(|| device.sites_in(tile).map(Value::Bel));
                let wires = has(Kind::Wire).then(|| device.wires_in(tile).map(Value::Wire));
                let pips = has(Kind::Pip).then(|| device.pips_in(tile).map(Value::Pip));
                (bels.into_iter().flatten())
                    .chain(wires.into_iter().flatten())
                    .chain(pips.into_iter().flatten())
            })
    }
}
