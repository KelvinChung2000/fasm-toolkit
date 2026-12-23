use super::fault::{Part, ProgramFault, closest_name};
use super::values::{AnyOf, Kind, List, PARTS, Region, Value};
use crate::layout::{offset, step};
use crate::{Device, Fault, SiteId, TileId};
use fasm::Direction;
use std::fmt::{self, Display, Formatter};
use std::rc::Rc;

/// A function that every program can call.
#[derive(Debug)]
pub struct LibraryFunction {
    pub name: &'static str,
    pub parameters: &'static [LibraryParameter],
    /// The types that the result can have. A function without one is a statement.
    pub result: &'static [Kind],
    /// What the function does, in one sentence.
    pub summary: &'static str,
    pub(super) run: Run,
}

#[derive(Debug)]
pub struct LibraryParameter {
    pub name: &'static str,
    /// The types that the argument can have.
    pub kinds: &'static [Kind],
}

type Compute = for<'a> fn(&'a Device, &[Value<'a>]) -> Result<Value<'a>, Box<Fault>>;

#[derive(Debug, Clone, Copy)]
pub(super) enum Run {
    Compute(Compute),
    Prohibit,
}

/// `up(from: Loc | Bel, by: Int) -> Loc | Bel`
impl Display for LibraryFunction {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{}({})", self.name, self.parameter_list())?;
        match self.result {
            [] => Ok(()),
            result => write!(f, " -> {}", AnyOf(result)),
        }
    }
}

impl LibraryFunction {
    pub(super) fn parameter_list(&self) -> String {
        let parameters = self.parameters.iter();
        let texts: Vec<_> = parameters
            .map(|LibraryParameter { name, kinds }| format!("{name}: {}", AnyOf(kinds)))
            .collect();
        texts.join(", ")
    }

    pub(super) fn find(name: &str) -> Option<&'static Self> {
        LIBRARY.iter().find(|function| function.name == name)
    }
}

const PLACES: &[Kind] = &[Kind::Loc, Kind::Bel];
const SOURCES: &[Kind] = &[
    Kind::Loc,
    Kind::List(&[Kind::Loc, Kind::Bel, Kind::Wire, Kind::Pip]),
];
const INTS: &[LibraryParameter] = &[
    parameter("number", &[Kind::Int]),
    parameter("by", &[Kind::Int]),
];
const STEPS: &[LibraryParameter] = &[parameter("from", PLACES), parameter("by", &[Kind::Int])];
const IN: &[LibraryParameter] = &[parameter("places", SOURCES)];
const NAMED: &[LibraryParameter] = &[
    parameter("at", &[Kind::Loc]),
    parameter("name", &[Kind::Str]),
];

const fn parameter(name: &'static str, kinds: &'static [Kind]) -> LibraryParameter {
    LibraryParameter { name, kinds }
}

const fn function(
    name: &'static str,
    parameters: &'static [LibraryParameter],
    result: &'static [Kind],
    summary: &'static str,
    run: Compute,
) -> LibraryFunction {
    LibraryFunction {
        name,
        parameters,
        result,
        summary,
        run: Run::Compute(run),
    }
}

/// Every function of the library.
pub const LIBRARY: &[LibraryFunction] = &[
    function(
        "up",
        STEPS,
        PLACES,
        "The tile or the similar Bel `by` steps to the smaller rows.",
        |device, arguments| moved(device, arguments, Direction::Up),
    ),
    function(
        "down",
        STEPS,
        PLACES,
        "The tile or the similar Bel `by` steps to the larger rows.",
        |device, arguments| moved(device, arguments, Direction::Down),
    ),
    function(
        "left",
        STEPS,
        PLACES,
        "The tile or the similar Bel `by` steps to the smaller columns.",
        |device, arguments| moved(device, arguments, Direction::Left),
    ),
    function(
        "right",
        STEPS,
        PLACES,
        "The tile or the similar Bel `by` steps to the larger columns.",
        |device, arguments| moved(device, arguments, Direction::Right),
    ),
    function(
        "loc",
        &[parameter(
            "of",
            &[Kind::Bel, Kind::Wire, Kind::Pip, Kind::Pin],
        )],
        &[Kind::Loc],
        "The tile that has the part.",
        location,
    ),
    function(
        "tile",
        &[parameter("at", &[Kind::Loc])],
        &[Kind::List(PARTS)],
        "Every Bel, wire and PIP of a tile.",
        tile,
    ),
    function(
        "region",
        &[
            parameter("from", &[Kind::Loc]),
            parameter("to", &[Kind::Loc]),
        ],
        &[Kind::List(PARTS)],
        "Every Bel, wire and PIP in the tiles between two corners.",
        region,
    ),
    function(
        "bels",
        IN,
        &[Kind::List(&[Kind::Bel])],
        "The Bels of a tile or a list.",
        |device, arguments| parts(device, arguments, Kind::Bel),
    ),
    function(
        "wires",
        IN,
        &[Kind::List(&[Kind::Wire])],
        "The wires of a tile or a list.",
        |device, arguments| parts(device, arguments, Kind::Wire),
    ),
    function(
        "pips",
        IN,
        &[Kind::List(&[Kind::Pip])],
        "The PIPs of a tile or a list.",
        |device, arguments| parts(device, arguments, Kind::Pip),
    ),
    function(
        "bel",
        NAMED,
        &[Kind::Bel],
        "The Bel of a tile with a computed name.",
        |device, arguments| {
            let [Value::Loc(tile), Value::Str(name)] = arguments else {
                unreachable!("{CHECKED}")
            };
            Ok(Value::Bel(bel_of(device, *tile, name)?))
        },
    ),
    function(
        "wire",
        NAMED,
        &[Kind::Wire],
        "The wire of a tile with a computed name.",
        |device, arguments| {
            let [Value::Loc(tile), Value::Str(name)] = arguments else {
                unreachable!("{CHECKED}")
            };
            wire_of(device, *tile, name)
        },
    ),
    function(
        "pin",
        &[
            parameter("of", &[Kind::Bel]),
            parameter("name", &[Kind::Str]),
        ],
        &[Kind::Pin],
        "The pin of a Bel with a computed name.",
        |device, arguments| {
            let [Value::Bel(bel), Value::Str(name)] = arguments else {
                unreachable!("{CHECKED}")
            };
            pin_of(device, *bel, name)
        },
    ),
    function(
        "name",
        &[parameter(
            "of",
            &[Kind::Loc, Kind::Bel, Kind::Wire, Kind::Pip, Kind::Pin],
        )],
        &[Kind::Str],
        "The name of a part. That of a wire, a PIP or a pin is without its tile or its Bel.",
        name,
    ),
    function(
        "kind",
        &[parameter("of", &[Kind::Bel, Kind::Loc])],
        &[Kind::Str],
        "The type of a Bel or a tile.",
        kind,
    ),
    function(
        "str",
        &[parameter("of", &[Kind::Int])],
        &[Kind::Str],
        "The decimal text of a number.",
        |_, arguments| {
            let [Value::Int(number)] = arguments else {
                unreachable!("{CHECKED}")
            };
            Ok(Value::Str(number.to_string().into()))
        },
    ),
    function(
        "len",
        &[parameter("of", &[Kind::List(&[])])],
        &[Kind::Int],
        "The number of items of a list.",
        |device, arguments| {
            let [Value::List(list)] = arguments else {
                unreachable!("{CHECKED}")
            };
            let count = i64::try_from(list.len(device));
            Ok(Value::Int(count.expect("a list fits in the memory")))
        },
    ),
    function(
        "div",
        INTS,
        &[Kind::Int],
        "The quotient, rounded so that `mod` is not negative.",
        |_, arguments| divided(arguments, "div", i64::checked_div_euclid),
    ),
    function(
        "mod",
        INTS,
        &[Kind::Int],
        "The rest of a division, which is not negative.",
        |_, arguments| divided(arguments, "mod", i64::checked_rem_euclid),
    ),
    LibraryFunction {
        name: "prohibit",
        parameters: &[parameter(
            "what",
            &[Kind::Bel, Kind::Wire, Kind::Pip, Kind::List(PARTS)],
        )],
        result: &[],
        summary: "Keeps every net and every cell of the design away from a part of the device.",
        run: Run::Prohibit,
    },
];

const CHECKED: &str = "a call checks the types of its arguments";

fn moved<'a>(
    device: &Device,
    arguments: &[Value<'a>],
    direction: Direction,
) -> Result<Value<'a>, Box<Fault>> {
    let [from, Value::Int(by)] = arguments else {
        unreachable!("{CHECKED}")
    };
    let direction = match (*by < 0, direction) {
        (false, direction) => direction,
        (true, Direction::Up) => Direction::Down,
        (true, Direction::Down) => Direction::Up,
        (true, Direction::Left) => Direction::Right,
        (true, Direction::Right) => Direction::Left,
    };
    let needed = by.unsigned_abs();
    match from {
        _ if needed == 0 => Ok(from.clone()),
        Value::Bel(bel) => {
            let distance = u32::try_from(needed).unwrap_or(u32::MAX);
            let found = step(device, *bel, direction, distance).map(Value::Bel);
            found.map_err(|found| {
                let fault = Fault::TooFewSites {
                    start: device.site_name(*bel).to_owned(),
                    site_type: device.site_type(*bel).to_owned(),
                    direction,
                    found: found.into(),
                    needed,
                };
                fault.into()
            })
        }
        Value::Loc(tile) => {
            let (column, row) = device.grid_place(*tile);
            let (columns, rows) = offset(direction);
            let tile_at = |distance: u64| {
                let distance = i32::try_from(distance).ok()?;
                let column = column.checked_add(columns.checked_mul(distance)?)?;
                device.tile_at(column, row.checked_add(rows.checked_mul(distance)?)?)
            };
            tile_at(needed).map(Value::Loc).ok_or_else(|| {
                let found = (1..).take_while(|&distance| tile_at(distance).is_some());
                let fault = ProgramFault::OutsideGrid {
                    from: device.tile_name(*tile).to_owned(),
                    direction,
                    found: found.count() as u64,
                    needed,
                };
                Fault::from(fault).into()
            })
        }
        _ => unreachable!("{CHECKED}"),
    }
}

fn location<'a>(device: &Device, arguments: &[Value<'a>]) -> Result<Value<'a>, Box<Fault>> {
    Ok(Value::Loc(match arguments {
        [Value::Bel(bel)] => device.site_tile(*bel),
        [Value::Wire(wire)] => device.tile_of(*wire),
        [Value::Pip(pip)] => device.tile_of_pip(*pip),
        [Value::Pin(pin)] => device.site_tile(pin.site),
        _ => unreachable!("{CHECKED}"),
    }))
}

fn in_region<'a>(corners: [TileId; 2], part: Option<Kind>) -> Value<'a> {
    Value::List(Rc::new(List::Region(Region { corners, part })))
}

fn tile<'a>(_: &Device, arguments: &[Value<'a>]) -> Result<Value<'a>, Box<Fault>> {
    let [Value::Loc(tile)] = arguments else {
        unreachable!("{CHECKED}")
    };
    Ok(in_region([*tile, *tile], None))
}

fn region<'a>(_: &Device, arguments: &[Value<'a>]) -> Result<Value<'a>, Box<Fault>> {
    let [Value::Loc(from), Value::Loc(to)] = arguments else {
        unreachable!("{CHECKED}")
    };
    Ok(in_region([*from, *to], None))
}

fn parts<'a>(
    device: &'a Device,
    arguments: &[Value<'a>],
    part: Kind,
) -> Result<Value<'a>, Box<Fault>> {
    let list = match arguments {
        [Value::Loc(tile)] => return Ok(in_region([*tile, *tile], Some(part))),
        [Value::List(list)] => list,
        _ => unreachable!("{CHECKED}"),
    };
    if let List::Region(Region {
        corners,
        part: None,
    }) = &**list
    {
        return Ok(in_region(*corners, Some(part)));
    }
    let items = list.values(device).flat_map(|value| match value {
        Value::Loc(tile) => {
            let corners = [tile, tile];
            let part = Some(part);
            Region { corners, part }.values(device).collect()
        }
        value if value.kind() == Some(part) => vec![value],
        _ => Vec::new(),
    });
    Ok(items.collect::<Vec<_>>().into())
}

fn name<'a>(device: &Device, arguments: &[Value<'a>]) -> Result<Value<'a>, Box<Fault>> {
    Ok(Value::Str(match arguments {
        [Value::Loc(tile)] => device.tile_name(*tile).into(),
        [Value::Bel(bel)] => device.site_name(*bel).into(),
        [Value::Wire(wire)] => device.wire_name(*wire).wire.into(),
        [Value::Pip(pip)] => {
            let pip = device.pip_name(*pip);
            format!("{} -> {}", pip.source, pip.destination).into()
        }
        [Value::Pin(pin)] => device.pin_name(*pin).into(),
        _ => unreachable!("{CHECKED}"),
    }))
}

fn kind<'a>(device: &Device, arguments: &[Value<'a>]) -> Result<Value<'a>, Box<Fault>> {
    Ok(Value::Str(match arguments {
        [Value::Bel(bel)] => device.site_type(*bel).into(),
        [Value::Loc(tile)] => device.tile_type_name(*tile).into(),
        _ => unreachable!("{CHECKED}"),
    }))
}

fn divided<'a>(
    arguments: &[Value<'a>],
    function: &str,
    divide: fn(i64, i64) -> Option<i64>,
) -> Result<Value<'a>, Box<Fault>> {
    let [Value::Int(number), Value::Int(by)] = arguments else {
        unreachable!("{CHECKED}")
    };
    let fault = match by {
        0 => ProgramFault::DivisionByZero {
            function: function.to_owned(),
        },
        _ => ProgramFault::Overflow {
            operation: function.to_owned(),
        },
    };
    let result = divide(*number, *by).map(Value::Int);
    result.ok_or_else(|| Fault::from(fault).into())
}

/// The Bel of `tile` called `name`, with or without the name of the tile before it.
pub(super) fn bel_of(device: &Device, tile: TileId, name: &str) -> Result<SiteId, Box<Fault>> {
    let tile_name = device.tile_name(tile);
    let short = |bel| {
        let full = device.site_name(bel);
        (full.strip_prefix(tile_name))
            .and_then(|rest| rest.strip_prefix('.'))
            .unwrap_or(full)
    };
    let mut bels = device.sites_in(tile);
    let found = bels.find(|&bel| short(bel) == name || device.site_name(bel) == name);
    found.ok_or_else(|| {
        let fault = ProgramFault::UnknownPart {
            owner: format!("tile {tile_name}"),
            part: Part::Bel,
            name: name.to_owned(),
            known: device
                .sites_in(tile)
                .map(|bel| short(bel).to_owned())
                .collect(),
        };
        Fault::from(fault).into()
    })
}

pub(super) fn wire_of<'a>(
    device: &Device,
    tile: TileId,
    name: &str,
) -> Result<Value<'a>, Box<Fault>> {
    device.wire(tile, name).map(Value::Wire).map_err(|_| {
        let fault = ProgramFault::UnknownWire {
            tile: device.tile_name(tile).to_owned(),
            name: name.to_owned(),
            similar: closest_name(name, device.wire_names(tile)),
        };
        Fault::from(fault).into()
    })
}

pub(super) fn pin_of<'a>(
    device: &Device,
    bel: SiteId,
    name: &str,
) -> Result<Value<'a>, Box<Fault>> {
    device.find_pin(bel, name).map(Value::Pin).ok_or_else(|| {
        let fault = ProgramFault::UnknownPart {
            owner: format!("Bel {}", device.site_name(bel)),
            part: Part::Pin,
            name: name.to_owned(),
            known: device
                .site_pins(bel)
                .map(|(name, _)| name.to_owned())
                .collect(),
        };
        Fault::from(fault).into()
    })
}
