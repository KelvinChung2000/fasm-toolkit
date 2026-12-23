<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/KelvinChung2000/fasm-toolkit/master/docs/_static/wordmark-dark.svg">
    <img alt="fasm-toolkit" src="https://raw.githubusercontent.com/KelvinChung2000/fasm-toolkit/master/docs/_static/wordmark-light.svg" height="88">
  </picture>
</h1>

A modern parser and manipulation toolkit for the [FPGA Assembly (FASM)](https://fasm.readthedocs.io/) format.

The parser and the writer are a Rust crate, [`crates/fasm`](crates/fasm), that other Rust tools can use without Python. Every operation works on one set of typed, immutable lines. It replaces the original [`fasm`](https://github.com/chipsalliance/fasm) package, and code written for that package can [keep its function names](#moving-from-the-fasm-package).

## Installation

fasm-toolkit is on [PyPI](https://pypi.org/project/fasm-toolkit/).

```
uv tool install fasm-toolkit   # command
uv add fasm-toolkit            # library, in a uv project
pip install fasm-toolkit       # library, with pip
```

With [Nix](https://nixos.org/), run the command without installing it or add it
to a profile.

```
nix run github:KelvinChung2000/fasm-toolkit -- format FILE
nix profile add github:KelvinChung2000/fasm-toolkit
```

The flake's `overlays.default` adds `fasm-toolkit` to nixpkgs and to every
Python package set, for example `python313Packages.fasm-toolkit`. Without flakes,
`nix-build` in a checkout builds the command against `<nixpkgs>`.

## Quick start

```python
from fasm_toolkit import parse_string

file = parse_string("CLB.A[3:0] = 4'b1010")
clb = file.with_feature_prefix("CLB")

print(clb.to_string())  # CLB.A[3:0] = 4'b1010
print(clb.to_string(canonical=True))  # CLB.A[1] / CLB.A[3], one bit per line
```

`parse_file` reads a path. Both return a `FasmFile`.

## Files and lines

`FasmFile` is an immutable sequence of lines. Each operation returns a new file.

```python
file.features()  # iterate over the features
file.with_feature_prefix("CLB")  # keep features under a prefix
file.filter(predicate)  # keep lines matching a predicate
file.without_comments()  # drop comments
file.canonical()  # one line per set bit, sorted
file.merged()  # merge bit ranges and sort by tile
file.to_string()  # FASM text
file[10:20]  # a slice is also a FasmFile
```

The lines are typed named tuples, so a type checker knows every field:

- `FasmLine` has `feature`, `annotations` and `comment`. Absent parts are `None`.
- `FasmFeature` has `name`, `low`, `high`, `value` and `value_format`. Its `address`
  property gives the bit range as one `Address`, and `canonical_bits()` gives one
  feature per set bit.
- `Annotation` has `name` and `value`, where `value` keeps its escapes as written.
  Use `text` to read it without escapes, and `Annotation.from_text` to build one.

Each type has `to_string()`, which returns its FASM text.

A feature written without a value has `value=1` and `value_format=None`, which
keeps `A.B` distinct from `A.B = 1`.

To write or edit FASM from Python, see the [cookbook](docs/cookbook.md).

## FASM++

FASM++ describes a placed and routed design: its Bels, their configuration and the paths between
their pins. It compiles to plain FASM for one device. Version 2 is a small typed language with
macros, functions and loops. [Version 1](#version-1) has only flat statements.

These words have one meaning in this text:

- A **Bel** is the smallest unit that the chip database gives a configuration and pins to. On
  FABulous, that is a BEL, such as a LUT with its flip-flop. On 7-series, it is a whole site, such
  as a slice, and not one LUT in it. The Python API calls it a site.
- A **wire** belongs to one tile. A **PIP** connects one wire of a tile to another wire of it.
  Wires that are one piece of metal, also across tiles, are a **node**.
- A **pin** is an input or an output of a Bel. A **cell** is a Bel that the design uses, and a
  **net** is a driver with the paths from it.
- A **gap** (`~>`) is a part of a path that is not routed yet.

The [grammar](docs/grammar.md) has every rule of the syntax.

### A complete example

This file, `shift.fasmpp`, is a shift register with four stages on the demo fabric of FABulous:

```
fasmpp 2
design shift for "eFPGA"

macro stage(at: Bel<FABULOUS_LC>) {
  ff = at {
    LUT.O = I0
    FF = ON { cell = "u_shift/q_reg" }
  }
  d = ff.I0
  q = ff.O
}

macro column<M: Macro, N: Int>(base: Bel) {
  for i in 0..N {
    s[i] = M(base + (0, -i))
    if i > 0 {
      s[i - 1].q ~> s[i].d
    }
  }
  d = s[0].d
  q = s[N - 1].q
}

din = X0Y14.B {}
dout = X0Y14.A {}
sr = column<stage, 4>(X1Y13.A)

din.O ~> sr.d
sr.q ~> dout.I
1'b0 ~> dout.T
1'b1 ~> din.T
prohibit(region(X2Y1, X3Y14))
```

- The first line gives the version of the language. The second line gives the name of the design and
  the part.
- A statement ends with its line. A `#` starts a comment.
- `stage` configures one Bel. `column` makes `N` stages, each one step above the last, and joins
  them.
- `sr` is an instance of `column`. `sr.d` and `sr.q` are pins that its macro names.
- `prohibit` keeps the design out of the tiles between two corners.

The [chip database](#chip-databases) of this fabric is in the repository. Unpack it, then route and
compile the design:

```
xz -dc tests/data/fabulous/demo.bin.xz > chipdb.bin
fasm-toolkit route shift.fasmpp --chipdb chipdb.bin > routed.fasmpp
fasm-toolkit compile routed.fasmpp --chipdb chipdb.bin > shift.fasm
```

`route` writes a flat design with a path for each gap. These are some of its lines:

```
sr.s[0].ff = X1Y13.A {
  LUT.O = I0
  FF = ON { cell = "u_shift/q_reg" }
}
sr.s[0].ff.O -> X1Y13/JN2BEG6 -> X1Y12/J2MID_ABa_BEG0 -> LA_I0 -> sr.s[1].ff.I0
1'b0 -> X0Y14/A_T -> dout.T
```

`compile` writes the FASM, which starts with these lines:

```
{ part = "eFPGA" }
X1Y13.A.INIT[15:0] = 16'hAAAA
X1Y13.A.FF { cell = "u_shift/q_reg" }
```

### Types

| Type | Values | Examples |
|---|---|---|
| `Int` | Whole number of 64 bits, with a sign | `4`, `1_000` |
| `Bool` | Truth value | `true`, `i > 0` |
| `Str` | Text on one line | `"I0"` |
| `Bits` | FASM value, with a width or without one | `16'hF0F0`, `1'b1` |
| `Loc` | Tile, as a place on the grid | `X1Y13`, `INT_L_X8Y20` |
| `Offset` | Number of columns and of rows between two tiles | `(0, -1)` |
| `Bel`, `Bel<KIND>` | Bel of any type, or of the type `KIND` | `X1Y13.A`, `SLICE_X0Y99` |
| `Wire` | Wire of a tile | `X1Y13/LA_O` |
| `Pip` | PIP of a tile | `X1Y13/LA_O -> JN2BEG6` as an argument |
| `Pin` | Pin of a Bel | `X1Y13.A.O` |
| `Net` | Net of a statement with paths | `n` after `n = a.O ~> b.I0` |
| `Macro` | Macro, with or without its `< >` arguments | `stage`, `column<stage, 4>` |
| `Instance` | Result of a macro call | `sr` |
| `List<T>` | List of items of the type `T` | `[1, 2]`, `0..4`, `region(X1Y1, X2Y2)` |

Each parameter has a type, and a call with another type is a fault. A variable has the type of its
value. `Bits` are the value of a setting or a feature, as in `macro lut<init: Bits>(at: Bel)`. They
have no arithmetic, and `==` compares them by their number. `1'b0` and `1'b1` are also the constants
of a path. A setting and a feature take an `Int` too.

These operators are in order, and the first one binds tightest:

| Operators | Operands |
|---|---|
| `~`, `-` before a value | `Bool` or a LUT input for `~`, `Int` or `Offset` for `-` |
| `*` | `Int`. An `Int` also multiplies an `Offset` |
| `+`, `-` | `Int`, or a `Loc`, a `Bel` or an `Offset` with an `Offset` after it. `+` also joins two `Str` |
| `..` | `Int`. `0..4` has the numbers 0 to 3 |
| `==`, `!=`, `<`, `<=`, `>`, `>=` | `Int`. `==` and `!=` also take two values of another type, but no `List`, `Net`, `Macro` or `Instance` |
| `&`, then `^`, then `\|` | `Bool` or LUT inputs |

Put a space before the `<` of a comparison, because `stage<4>` without one starts `< >` arguments.
In `< >`, put a comparison with `<`, `<=`, `>` or `>=` in `( )`, as in `cell<(i < 4)>`. `==` and `!=`
need no `( )`, as in `cell<i == 0>`. Division has no operator. Use the functions `div` and `mod`.

### Relative places

```
base = X1Y13.A
above = base + (0, -1)
STEP = (3, -2)
far = base + STEP * 2
next = X1Y13 + (0, -1)
```

- `(COLUMNS, ROWS)` is an `Offset`. It counts every tile of the grid. A negative number of rows goes
  up and a negative number of columns goes left.
- A `Bel` plus an `Offset` is the Bel of the same type at the same place of the other tile, so
  `above` is `X1Y12.A`. A `Loc` plus an `Offset` is the other tile.
- A place outside the grid is a fault, and so is a tile without such a Bel. This also holds for each
  `+` of a sum. Join the offsets first where that matters, as in `base + (a + b)`.
- A step after a sum needs `( )`, as in `(base + (0, -1)).O`.

### Names and scopes

```
base = X1Y13.A
for i in 0..2 {
  here = base + (0, -i)
  lc[i] = here {
    FF = ON
  }
}
`u_core/q[3]` = lc[0].O ~> lc[1].I0
```

- `NAME = VALUE` gives a name its value. A name gets a value once. A second value is a fault.
- A name has letters, digits and `_`, and does not start with a digit. Put any other name in
  backticks, and a reserved word such as `in` too. Double quotes are only for a `Str`.
- `s[0]` and `a.b` are names too. If the indices of `s` are 0, 1, 2 and so on, then `s` is also a
  list, with `len(s)` and `for x in s`.
- Each turn of a `for` has its own plain names, such as `here`. Names with an index or a dot, such as
  `lc[i]`, belong to the file or the macro around the loop. An `if` has no names of its own.
- A macro and a function see the names of their file. Their own names can hide those.

A name stands for the first of these that exists: a name in the blocks around it, a name of the
file, a function of the library, a tile, a Bel. You cannot define a name that the library, a tile or
a Bel already has.

- `X1Y13.A` is a Bel of a tile. A Bel with a name of its own needs no tile, as in `SLICE_X0Y99`.
- `X1Y13/LA_O` is a wire of a tile.
- `lc[0].O` is a pin of a Bel.
- `sr.d` is a name in the body of the macro that made the instance `sr`.

### Configure a Bel

`BEL { ENTRIES }` configures a Bel. With `NAME =` before it, `NAME` is the name of the cell and also
stands for the Bel. `X0Y14.B {}` uses a Bel and sets nothing.

```
lc = X1Y13.A {
  LUT.O = I0 & ~I1 | I2 ^ I3
  FF = ON { cell = "u/q_reg" }
  SET_NORESET
}
table = X1Y13.B {
  INIT = 16'hF0F0
}
masks = X1Y13.C {
  for i in 0..4 {
    INIT[i * 4] = 1
  }
}
```

The chip database decides what an entry means:

- `LUT.OUTPUT = FUNCTION` is the equation of a LUT output. It has the inputs of the LUT, `Bool`
  values, `1'b0`, `1'b1` and the operators `~`, `&`, `^` and `|`.
- `NAME = VALUE` is a setting, if the Bel has one with that name. The value is an option, such as
  `ON`, or a number. Put an option that is not a name in double quotes, as in `"1.0"`.
- Any other entry is a FASM feature. Its name leaves out the tile and the Bel. A name with a
  `[bit]` or `[high:low]` is always a feature.
- An entry can end with annotations. `compile` writes them on each FASM line of the entry.

A `for` or an `if` in the braces holds entries. An entry can use the values of the program. A `Bool`
with the name of a LUT input is a fault in an equation of that LUT. A number or a `Str` with the name
of an option is a fault in that setting. A second configuration of one Bel is a fault too.

An equation and a number of the same LUT can stand side by side if they agree. A LUT of a 7-series
slice can have two equations, such as `ALUT.O5 = A1 & A2` beside `ALUT.O6 = A3`. `compile` then
rejects a net at `A6`, unless its constant is `1'b1`.

### Paths

This design is for 7-series, whose chip database is not in the repository:

```
fasmpp 2
design demo for "xc7a35tcsg324-1"

l0 = SLICE_X64Y56 {
  AFFMUX = O6
  ALUT.INIT = 64'hF0F0
  BLUT.O6 = B1 & ~B2 | B3 ^ (B4 | 1'b0)
  AFF.ZINI
}
io = IOB_X1Y51 {}

n = [
  l0.AQ -> INT_R_X41Y56/IMUX1 -> l0.A3,
  INT_R_X41Y56/LOGIC_OUTS4 -> SE6BEG0 -> INT_R_X43Y52/EL1BEG_N3,
  INT_R_X43Y52/EL1BEG_N3 -> INT_R_X43Y51/SR1BEG_S0 -> IMUX34 -> OLOGIC_X1Y51.D1 -> OLOGIC_X1Y51.OQ -> io.O,
]
```

A path has `->` or `~>` between its steps. It starts at an output pin, a wire, a PIP, a net, `1'b0`
or `1'b1`. Each step after that is a pin, a wire or a PIP. The last step can be a list, as in
`-> [LA_I0, LB_I0]`, which stands for one path to each item.

- `->` states the way to the next step. `compile` finds the one PIP there. If several PIPs fit,
  `compile` lists them, and you write the source wire of one of them as a step before it.
- `~>` is a gap. `compile` reports it, and `route` fills it.
- After a wire, a single name is a wire of the same tile. `SE6BEG0` above is in `INT_R_X41Y56`. If a
  value of the program has that name too, that is a fault. Write the wire with its tile then.

Write a wire step as the destination of a PIP. If the tile of the wire has no PIP from the step
before it, `compile` takes the PIP of another tile that the node of the wire crosses. A step to
another wire of the same node adds no PIP. You can leave out a PIP that is always on, if it is the only way to the next
step, and the default PIP of a wire. `compile` then adds it.

A path can go through a Bel, from an input pin to an output pin of it. `OLOGIC_X1Y51.D1 ->
OLOGIC_X1Y51.OQ` does that, and `compile` adds the features for it. It fails if the chip database
has none.

### Nets

```
src = X1Y13.A {}
a = X1Y12.A {}
b = X1Y11.A {}

clk = src.O ~> a.I0
clk ~> [b.I0, b.I1]
ties = [1'b0 ~> a.I1, 1'b0 ~> b.I2]
```

- Statements with one driver pin make one net. `clk` above has three paths.
- `NAME = PATH` names the net, and `NAME = [PATH, PATH]` names a net of several paths. A net has at
  most one name, and one driver.
- A path that starts at a net starts at its driver. A path that starts at a wire joins the net that
  reaches this wire, in any order of the text.
- Each statement that starts at a constant is a net of its own.
- A net without a name is called after its driver, such as `sr.s[0].ff.O`. If a net has several paths
  from a constant and no name, the flat design calls it `gnd` or `vcc`.
- A Bel that has no configuration, but has a pin in a path, is a cell with the name of the Bel.

### Macros

A macro makes hardware. `NAME = MACRO(ARGUMENTS)` runs its body and gives an instance, and the
instance needs the name. `( )` takes the arguments of one instance. `< >` takes the arguments of the
macro itself, so `column<stage, 4>` is a macro that you can give to another macro.

- The names in the body are the parts of the instance. In the example, `sr.s[0].ff` is a cell, and
  `sr.d` is one of its pins. The flat design has the same names.
- The body computes each place from the arguments. `base + (0, -i)` is
  `i` tiles above `base`.
- In a loop, give each instance an index, as in `s[i] = M(base + (0, -i))`.
- A macro can call other macros and itself. An `if` must end the recursion.

### Functions, loops and conditions

```
fn inputs(of: Bel, count: Int) -> List<Pin> {
  for i in 0..count {
    found[i] = pin(of, "I" + str(i))
  }
  return found
}

src = X1Y13.A {}
if kind(src) == "FABULOUS_LC" {
  src.O ~> inputs(X1Y12.A, 4)
} else {
  src.O ~> X1Y12.A.I0
}
```

- `fn` computes a value and needs a `return`. It makes no hardware, so a configuration, a path, a
  FASM feature and `prohibit` are faults in it.
- `for NAME in LIST` runs its block once for each item. A range such as `5..2` is empty.
- `if` needs a `Bool`. More branches are `else if` and `else`, on the line of the `}` before them.
- A macro and a function are at file level. You can use them above the line that defines them. You
  can use a variable only below its line.

### Library

| Function | Result |
|---|---|
| `up(from, by)`, `down(from, by)`, `left(from, by)`, `right(from, by)` | `Loc` or `Bel` that is `by` steps from the `Loc` or `Bel` `from` |
| `loc(of)` | `Loc` of a `Bel`, `Wire`, `Pip` or `Pin` |
| `tile(at)` | List of every Bel, wire and PIP of the tile `at` |
| `region(from, to)` | List of every Bel, wire and PIP in the tiles between two corners |
| `bels(places)`, `wires(places)`, `pips(places)` | List of the Bels, wires or PIPs of a `Loc` or a list |
| `bel(at, name)` | `Bel` of the tile `at` that has the name `name`, a `Str` |
| `wire(at, name)` | `Wire` of the tile `at` that has the name `name` |
| `pin(of, name)` | `Pin` of the Bel `of` that has the name `name` |
| `name(of)` | `Str` with the name of a `Loc`, `Bel`, `Wire`, `Pip` or `Pin`. A wire, a PIP and a pin leave out their tile or Bel |
| `kind(of)` | `Str` with the type of a `Bel` or a `Loc` |
| `str(of)` | `Str` with the decimal digits of an `Int` |
| `len(of)` | `Int` with the number of items of a list |
| `div(number, by)`, `mod(number, by)` | Quotient and remainder, where the remainder is never negative |
| `prohibit(what)` | No result. The design stays out of a `Bel`, `Wire`, `Pip` or list of them |

From a Bel, one step is the next tile that has a Bel of the same type at the same place. Tiles
without one do not count. From a `Loc`, one step is the next tile of the grid. A negative `by` goes
the other way.

`up` goes to the smaller rows of the grid. The names of the tiles can count the other way. From
`X1Y13.A` of the FABulous demo, one step up is `X1Y12.A`. From `SLICE_X0Y100` on 7-series, it is
`SLICE_X0Y101`.

### Prohibit parts of the device

```
prohibit(region(X2Y1, X3Y14))
prohibit(wires(X1Y5))
prohibit([X1Y13.B, X1Y13/LB_O])
prohibit(X1Y13/LA_O -> JN2BEG6)
```

`prohibit` binds the whole design: the lines above it, the macros and the imported files too. `route`
finds no path in a prohibited part. A cell or a written path there is a fault.

- A prohibited wire keeps nets out of its whole node.
- A prohibited PIP leaves its two wires free.
- For a tile, write `prohibit(tile(X1Y13))`, because a `Loc` alone is not a list.
- `prohibit` does not bind [lines of FASM](#lines-of-fasm).

### Import other files

This file is `lib.fasmpp`:

```
fasmpp 2
design lib for "eFPGA"

width = 4
pad = X0Y14.A {}

macro buffer(at: Bel<FABULOUS_LC>) {
  c = at {
    LUT.O = I0
  }
  d = c.I0
  q = c.O
}
```

A file in the same folder can use its names:

```
fasmpp 2
design top for "eFPGA"

import "lib.fasmpp" as lib

b = lib.buffer(X1Y5.A + (0, lib.width))
b.q ~> lib.pad.I
```

- `import` lines are above all other statements. A path is relative to the file with the line.
- With `as lib`, the names of the file are parts of `lib`. Without `as`, they are visible as they
  are, and a name that both files define is a fault.
- An import also brings the hardware that the file makes, such as the cell `lib.pad`. A second
  import of a file under the same name adds nothing.
- An imported file has a header of version 2, for the same device.

### Lines of FASM

A FASM feature can stand on a line of its own in a file or a macro. Its first name must be a tile:

```
X1Y13.A.INIT[15:0] = 16'hAAAA
X1Y13.A.FF
```

### The flat form

A flat design has no macros, functions, loops and imports. It has only cells, FASM lines, `prohibit`
and nets. `elaborate` writes it with the gaps still open, and `route` writes it with paths in their
place:

```
fasm-toolkit elaborate shift.fasmpp --chipdb chipdb.bin
```

The flat text is in the same language, so every command reads it, and it gives the same design. It
has no comments. All nets come after all cells. `elaborate` and `route` do not change the source file.

### Compile a design

A fault is an error in the design. `compile` lists every fault with its line, and writes no FASM if
it finds one. A fault in a macro or a function also names the calls around it:

```
shift.fasmpp:17 (via sr = column(...) on line 26): the path from sr.s[0].ff.O to sr.s[1].ff.I0 is open. Run `route` to fill it, or write its steps
```

It rejects unknown names, two drivers on one wire, a step that no PIP makes, open gaps, and two
features that give one bit different values. `--json` writes the faults to stderr as JSON. The
`code` of a fault, such as `open-gap`, is one word for its kind. `via` has the calls. `file` is there
if the line is in an imported file.

### Route the gaps

`route` fills the gaps of every net, or of the nets that `--net` picks by name. `*` is any text. The
other gaps stay open:

```
fasm-toolkit route shift.fasmpp --chipdb chipdb.bin --net din.O --net "sr.*"
```

- Each path has the fewest free PIPs, in the order of the flat text. It avoids the wires of other
  nets, prohibited parts and features that give one bit two values. Fewest PIPs does not mean
  lowest delay.
- `route` moves no net to make room. If a gap has no free path, change the order of the nets, or
  write some of the steps.
- `route` does not search PIPs that need features in other tiles, such as those of a clock network.
- A gap without a path is a fault that names both ends and what is in the way. `route` then writes
  nothing.

### Search the device

`query downhill` lists the PIPs that a wire can drive, and `query uphill` those that can drive it.
They look in every tile that its node crosses. Each result is a path that you can put in a design:

```
fasm-toolkit query downhill X1Y13 LA_O --chipdb chipdb.bin
fasm-toolkit query uphill X1Y12 LA_I0 --chipdb chipdb.bin
```

`query route` lists routes with the fewest PIPs from an output pin to an input pin:

```
fasm-toolkit query route X1Y13.A O X0Y14.A I --design shift.fasmpp --chipdb chipdb.bin
```

It avoids the wires and the Bels that the design uses, and starts anywhere that the net already
reaches. To move a route, delete it first. Without `--design`, the device is empty. `--count` gives
more routes. `query route` does not search routes through LUTs, nor the PIPs that `route` leaves out.

### Lift FASM of nextpnr

`lift` makes a flat design from the FASM that nextpnr writes. The design compiles to the same bits:

```
fasm-toolkit lift top.fasm --chipdb chipdb.bin > top.fasmpp
```

If the chip database serves more than one part, name the part with `--part`, unless the FASM has it
as the annotation `part`. Each cell has the name of its Bel. A net that passes through a LUT becomes
one net for each driver, called `net@site.pin`. `lift` adds the PIPs without bits that nextpnr leaves
out between a net and its driver.

### Macros in synthesis and in place and route

`stub` writes a black box for a macro, so that you can use it in HDL. The macro must have one
parameter in `( )`, a `Bel`. Give its `< >` arguments in the name, and choose `--verilog` or `--vhdl`:

```
fasm-toolkit stub shift.fasmpp --macro "column<stage, 4>" --verilog --chipdb chipdb.bin
```

```verilog
(* blackbox *)
module column_stage_4 (
  input d,
  output q
);
endmodule
```

- The ports are the names in the body that stand for a pin or a wire. An input that a net of the
  macro drives is not a port. A wire is an output if its driver is in the macro.
- `a[0]` to `a[3]` are the bus `a`. Its numbers start at 0 without a gap.
- A name that the HDL does not allow is escaped, such as `\y.q ` in Verilog and `\y.q\` in VHDL. The
  Yosys plugin of GHDL keeps the backslashes as part of an escaped name.

`query anchors` lists the Bels where a macro has no fault. A gap does not leave a Bel out:

```
fasm-toolkit query anchors "column<stage, 4>" shift.fasmpp --chipdb chipdb.bin
```

Both commands evaluate the macro alone, without the hardware of its file.

### FASM++ in Python

`load_design` evaluates a file to a flat `Design`. The other functions take it and give a new one:

```python
from pathlib import Path

from fasm_toolkit import (
    Device,
    Hdl,
    anchors,
    compile_design,
    footprint,
    load_design,
    route_design,
    stub,
    write_design,
)

path = Path("shift.fasmpp")
device = Device.open(Path("chipdb.bin"))
design = load_design(path, device=device)
routed = route_design(design, device=device, nets=["din.O", "sr.*"])
print(write_design(routed, device=device).text)
print(compile_design(route_design(routed, device=device), device=device).to_string())

verilog = stub(path, ["column<stage, 4>"], device=device, hdl=Hdl.VERILOG)
bel = anchors("stage", path, device=device)[0]
used = footprint("stage", path, bel=bel, device=device)
for port in used.ports:
    print(port.name, port.direction.name)
```

`footprint` returns the Bels, the PIPs and the ports of a macro at one Bel. An open gap in the macro
is a fault there. The [API reference](docs/api.md) has the types.

### Limits

Each limit is a fault that says what to change:

- Brackets, braces and `< >` nest at most 256 levels deep.
- Calls of macros and functions nest at most 256 levels deep.
- A range has at most 16777216 numbers.
- The loops and calls of a program take at most 16777216 steps. Each turn, each call and each
  statement in them is a step.
- An `Int` has 64 bits. Write a larger number as `Bits`.

### Version 1

A file that starts with `fasmpp 1` has another form. It has only instances with FASM lines, and nets
that list each PIP:

```
fasmpp 1
design "blinky" part "xc7a35tcsg324-1"

inst "counter" SLICEM at SLICE_X64Y50 {
  AFF.ZINI
}

net "r_count[0]" {
  outpin "counter" AQ
  inpin "counter" A3
  pip CLBLM_R_X41Y50 CLBLM_M_AQ -> CLBLM_LOGIC_OUTS4
  pip INT_R_X41Y50 LOGIC_OUTS4 -> IMUX1
  pip CLBLM_R_X41Y50 CLBLM_IMUX1 -> CLBLM_M_A3
}
```

`compile`, `query route --design` and `format` read it too. Where a net breaks, `compile` suggests
each PIP that would join it. [tests/data/blinky.fasmpp](tests/data/blinky.fasmpp) is a complete
design. `upgrade` rewrites such a file as a flat design of version 2, with the same bits and PIPs:

```
fasm-toolkit upgrade blinky.fasmpp --chipdb chipdb.bin > blinky2.fasmpp
```

- It writes one path for each sink. Annotations stay, and comments go.
- A line of an instance becomes a setting if exactly one setting says the same. LUT numbers do not
  become equations.
- A name that version 2 does not allow changes, and stderr says to what.
- `upgrade` fails if the design has a fault, also one that version 1 does not look for, such as two
  features that disagree on a bit.

`lift --fasmpp 1` writes version 1.

## Chip databases

A device comes from one file: a chip database of
[nextpnr-himbaechel](https://github.com/YosysHQ/nextpnr/tree/master/himbaechel) with FASM
names. The chip data gives the wires, PIPs and nodes. A FASM section at the end of the
file gives the names of tiles, sites, pins and features, and says which LUTs and settings a
site has.

**No published generator writes FASM names yet.** A chip database without them is
rejected.

```python
from pathlib import Path

from fasm_toolkit import Device

device = Device.open(Path("chipdb.bin"))
print(device.parts)  # the parts that the chip database serves
node = device.node(device.wire(tile=device.tile("INT_R_X41Y50"), name="IMUX1"))
for pip in device.uphill(node):
    print(device.pip_name(pip), device.kind(pip).name)
```

`device.configuration(pip)` returns the features that switch a PIP on, and raises an
error if they are not known.
`device.luts(site)` and `device.settings(site)` return the LUTs and the settings of a site,
and `device.lut` and `device.setting` find one by its name.
`load_design`, `route_design`, `compile_design`, `write_design`, `lift_design`, `upgrade_design`,
`occupy`, `anchors`, `footprint` and `stub` take the same `Device`.

### Adding FASM names

A generator creates every tile and PIP, so it knows their FASM names. It passes them to
`add_fasm_names` together with the finished chip data:

```python
from fasm_toolkit import PipKind
from fasm_toolkit.chipdb import (
    Bit,
    FasmNames,
    Feature,
    Pip,
    Tile,
    TileType,
    add_fasm_names,
)

switch = TileType(
    chip_type="SWITCH",
    pips={("IN", "OUT"): Pip(kind=PipKind.PROGRAMMABLE, feature="IN.OUT")},
    sites=[],
    features=[Feature(name="IN.OUT", bits=[Bit(number=0)])],
)
names = FasmNames(
    known_ids=[],  # the strings of constids.inc, if the generator has that file
    parts=["my-part"],
    tile_types={"SWITCH": switch},
    tiles={(0, 0): Tile(name="X0Y0", tile_type="SWITCH", sites=[])},
)
Path("chipdb.bin").write_bytes(add_fasm_names(chip_data, names=names))
```

Every PIP of a tile type and every tile of the grid must have an entry. A PIP inside a
site has no FASM name, so its entry is `None`.
A `Site` lists its LUTs with the pins that each output reads, and its settings. A setting is
a number (`Word`) or a choice of options, where each option sets some features.
`site_settings(prefix, features)` makes the settings of a site from its features.
FASM++ writes the names of tiles, sites, site types, pins, wires, LUTs, LUT outputs and
settings. A name starts with a letter and has only letters, digits and `_`. The name of a site
or a setting can join such names with dots, and an option can be any text on one line.
`Device.open` rejects any other name, except on a wire that no named PIP touches.
[`examples/03_add_fasm_names.py`](examples/03_add_fasm_names.py) names tiles with sites.
Rust programs call `with_fasm_names` of the crate
[`himbaechel-chipdb`](crates/himbaechel-chipdb).

## Moving from the `fasm` package

`fasm_toolkit.old_fasm` has the functions, line types and field names of the `fasm`
package. To run existing code on fasm-toolkit, change only the import:

```python
import fasm_toolkit.old_fasm as fasm

lines = fasm.parse_fasm_filename("top.fasm")
merged = fasm.output.merge_and_sort(lines)
print(fasm.fasm_tuple_to_string(merged), end="")
```

Invalid input raises a subclass of `fasm_toolkit.FasmError`, where `fasm` raises
`Exception` or `AssertionError`. Each line is converted to the old types, so parsing
takes 26% to 29% longer than `parse_file` on three of the designs below.

New code should use the main API:

| `fasm` | `fasm_toolkit` |
|---|---|
| `parse_fasm_string(s)`, `parse_fasm_filename(f)` | `parse_string(s)`, `parse_file(f)` |
| `fasm_tuple_to_string(lines)` | `file.to_string()` |
| `fasm_line_to_string(line)` | `line.to_string()` |
| `set_feature_to_str(f)`, `set_feature_width(f)` | `f.to_string()`, `f.width` |
| `canonical_features(f)` | `f.canonical_bits()` |
| `output.merge_and_sort(lines)` | `file.merged()`, which writes each comment group once |
| `line.set_feature.feature` | `line.feature.name` |
| `f.start`, `f.end` | `f.low`, `f.high` |

## Speed

The table compares `parse_file` with the ANTLR parser of the `fasm` package
([commit `2f57ccb`](https://github.com/openXC7/fasm/tree/2f57ccb)), without import time
(median of 7 runs). The designs are in `tests/data/openxc7`. The
fasm-toolkit times are from version 0.1.0, before its parser moved to Rust.

| Design | Lines | ANTLR | fasm-toolkit | Speed-up |
|---|---:|---:|---:|---:|
| LiteX DDR, Arty S7 | 171,682 | 0.85 s | 0.34 s | 2.5x |
| LiteX DDR, Kintex-7 | 285,188 | 1.47 s | 0.50 s | 2.9x |
| LiteX Linux, VC707 | 371,339 | 1.96 s | 0.68 s | 2.9x |
| Sonata Linux | 859,472 | 4.78 s | 1.58 s | 3.0x |
| CDC6000, VC707 | 1,708,572 | 9.52 s | 3.37 s | 2.8x |

The times are from CPython 3.11 on Linux with a Ryzen 9 7950X.

Garbage collection is paused for the whole process during a parse, because a
parse creates many objects and frees almost none.

ANTLR is faster in two cases:

- **Many assignments.** In generated files, ANTLR was faster above about 23%
  assignment lines, and 1.8x as fast when every line was an assignment. The
  five designs above have 3% to 5%.
- **Small files.** fasm-toolkit takes about 45 ms longer to import.

## Editor

`fasm-toolkit lsp` serves an editor with the Language Server Protocol: faults as you type,
definitions, hover, completion, formatting and syntax highlighting. In Neovim 0.11 or later:

```lua
vim.filetype.add({ extension = { fasmpp = "fasmpp" } })
vim.lsp.config("fasm", { cmd = { "fasm-toolkit", "lsp", "--chipdb", "chipdb.bin" }, filetypes = { "fasmpp" } })
vim.lsp.enable("fasm")
```

VS Code needs the extension in [`editors/vscode`](editors/vscode).
Its README has the steps to build and install it. Then set `fasm-toolkit.chipdb` to the chip database.

## Command line

```
fasm-toolkit format FILE         # reformat FASM or FASM++, preserving intent
fasm-toolkit format --check FILE # exit with code 1 if format would change the file
fasm-toolkit canonicalize FILE   # canonical form, sorted and de-duplicated
fasm-toolkit merge FILE          # merge bit ranges and sort
fasm-toolkit parse FILE          # print the parsed lines for inspection
```

Data goes to stdout, so commands stay pipeable. Add `-v` (info) or `-vv`
(debug) to send logs to stderr.

## Logging

Logging uses [loguru](https://github.com/Delgan/loguru). Following loguru's
guidance for libraries, fasm-toolkit stays silent by default. A consuming
application turns it on with one call.

```python
from loguru import logger

logger.enable("fasm_toolkit")  # opt in
```

The `fasm-toolkit` command enables it automatically and exposes the level
through `-v` / `-vv`.

## Development

Dependencies are managed with [uv](https://github.com/astral-sh/uv). The `dev`
dependency group is installed by default.

```
uv sync                 # set up the environment (includes dev tools)
uv run pytest           # run the test suite
uv run ruff check       # lint
uv run ruff format      # format
uv run ty check         # type-check the library
cargo test --workspace                         # test the Rust crates
cargo clippy --workspace --all-targets         # lint the Rust code
uv sync --extra docs && uv run sphinx-build -b html docs docs/_build/html  # docs
```

A build needs a [Rust toolchain](https://rustup.rs). `uv sync` and `uv run` build
the native module again when a Rust file changes.

Install the git hooks with `uv run pre-commit install`.

With Nix, `nix develop` opens a shell with the dependencies, the Rust toolchain,
`maturin`, `pytest`, `ruff` and `ty`. Run `maturin develop` in a virtual
environment there to build the native module. `nix flake check` builds the package and runs the test suite.

The parity tests in `tests/test_parity.py` compare output against a reference
`fasm` checkout in a sibling `../fasm` directory and are skipped when it is not
present.

The device tests read two small invented chip databases, `tests/data/two-tile.bin` and
`tests/data/source-first.bin`. The Rust tests describe them in
`crates/fasm-device/tests/common`, and `examples/03_add_fasm_names.py` gives the same names
as the second file. After a change there, write the files again:

```
cargo run -p fasm-device --example write_fixtures
```

`tests/test_openxc7_designs.py` compares output on 13 real designs with digests
recorded from the `fasm` package, so it needs no checkout. It takes about 70 s and
1.5 GB of memory. To skip it, pass `--ignore tests/test_openxc7_designs.py`.

`tests/test_fabulous_design.py` lifts and compiles a counter on the demo fabric of
[FABulous](https://github.com/FPGA-Research/FABulous). Its files are in
`tests/data/fabulous`, with the licence of FABulous.

## Releasing

Releases are automated with
[release-please](https://github.com/googleapis/release-please) and published to
PyPI by GitHub Actions:

- Commits to `master` use [Conventional Commits](https://www.conventionalcommits.org/)
  (`feat:`, `fix:`, ...). release-please opens and maintains a release PR with the
  next version and changelog.
- Merging that PR tags the release, which triggers a build of the wheels
  and the sdist, then `uv publish` to PyPI.
- The version is in `Cargo.toml`. release-please raises it, so it never needs to be
  edited by hand.

Publishing uses a PyPI
[trusted publisher](https://docs.pypi.org/trusted-publishers/) for
`release-please.yml`, so it needs no token. release-please needs *Allow GitHub
Actions to create and approve pull requests*, under *Settings > Actions >
General*. The release workflow can also be run manually via
*workflow_dispatch* to publish the latest tag.

## Status and roadmap

FASM++ version 2 has cells, nets, macros, functions and gaps that `route` fills. Low-level
bitstream hooks are planned.
