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

FASM++ is a superset of FASM that also describes placed instances and routed
nets. It compiles to plain FASM.

```
fasmpp 2
design demo for "xc7a35tcsg324-1"

inst l0 = SLICEM(SLICE_X64Y56) {
  AFFMUX: O6
  ALUT.INIT: 64'hF0F0
  BLUT.O6 = B1 & ~B2 | B3 ^ (B4 | 1'b0)
  AFF.ZINI
}
inst io = IOB33S(IOB_X1Y51)

net n {
  l0.AQ -> INT_R_X41Y56/IMUX1 -> l0.A3
  INT_R_X41Y56/LOGIC_OUTS4 -> SE6BEG0 -> INT_R_X43Y52/EL1BEG_N3
  INT_R_X43Y52/EL1BEG_N3 -> INT_R_X43Y51/SR1BEG_S0 -> IMUX34 -> OLOGIC_X1Y51(D1 -> OQ) -> io.O
}
```

```
fasm-toolkit compile design.fasmpp --chipdb chipdb.bin > design.fasm
```

`--chipdb` takes a [chip database](#chip-databases) that lists the FASM names of the
device.

`compile` lists every fault with its line and writes nothing if it finds one. It
rejects an unknown name, a site used twice, a wire with two drivers, a pin or
PIP that its net does not reach, and two features that give one bit of a tile different
values. Where a net breaks, it suggests each PIP that would
join it. To repair a misspelt PIP, delete its line and add the suggestion once. `--json`
writes the faults and suggestions to stderr as JSON. The `code` of a fault, such as
`unreached-pip`, is one word for its kind.

`lift` makes a FASM++ design from the FASM that nextpnr writes:

```
fasm-toolkit lift top.fasm --chipdb chipdb.bin > top.fasmpp
```

If the chip database serves more than one part, name the part with `--part`, unless the
FASM names it. What `compile` writes for version 2 does, in its first line
`{ part = "xc7a35tcsg324-1" }`. Compiling the design gives the same bits. A net that passes through a LUT becomes one net per
driver, called `net@site.pin`. `lift` adds the PIPs without bits that nextpnr leaves
out between a net and its driver. Instances take the names of their sites.

`query` lists the PIPs that a wire can drive, or that can drive it, in every tile its
node crosses. Each result is a statement that a net of version 2 can hold:

```
fasm-toolkit query downhill INT_R_X41Y50 LOGIC_OUTS4 --chipdb chipdb.bin
fasm-toolkit query uphill INT_R_X41Y50 IMUX1 --chipdb chipdb.bin
```

`query route` lists routes with the fewest PIPs from an output pin to an input pin:

```
fasm-toolkit query route SLICE_X64Y54 AQ SLICE_X65Y51 B2 \
  --design top.fasmpp --chipdb chipdb.bin
```

It avoids the wires and sites that the design uses and starts anywhere that the net
already reaches. To move a route, delete it first. Leave out `--design` to search
an empty device. Fewest PIPs does not mean lowest delay. Routes through LUTs are not
searched, nor are PIPs that need features in other tiles, such as those of a clock
network.

### Names

- `l0.AQ` is a pin of the instance `l0`, or a port of a copy of a macro. The last dot divides the
  two names. A dot after a slash, as in `seg[0]/l0.AQ`, is of a pin too.
- `INT_R_X41Y56/IMUX1` is a wire with its tile. A single word in a path is a wire in the tile of
  the last wire before it.
- `OLOGIC_X1Y51(D1 -> OQ)` is a path through a site.
- The name of an instance, net, macro, port, design or prefix needs quotes only if it has other
  characters than letters, digits, `_ $ . /` and pairs of `[ ]`, or if it would read as something
  else. Quote each name by itself: `"it's".A1`, `ff."odd port"`.
- `1'b0` and `1'b1` are the constants, in a path and in a LUT equation.

### Instances

- `inst NAME = TYPE(SITE)` puts a site type or a [macro](#macros-and-other-files) at a site. A site
  name may have dots, such as `X1Y2.A`.
- `NAME: VALUE` is a setting of the site. The value is an option or a number. Put quotes around
  an option that is not a name, such as `"1.0"`.
- `LUT.OUTPUT = FUNCTION` is the equation of one LUT output. `~` binds tightest, then
  `&`, `^` and `|`. A function has at most 256 levels of `~` and parentheses.
- LUT equations and the number of the same LUT may stand side by side. `compile` rejects
  them if they disagree on an entry of the table, and otherwise writes one line.
- A LUT may give two functions, such as `ALUT.O5 = A1 & A2` beside `ALUT.O6 = A3`. The
  output with fewer inputs has the entries where the other inputs are low, if the other equation
  does not depend on those inputs. That equation holds while they are high, so `compile` rejects
  a net at such an input unless its constant is `1'b1`.
- A setting or an equation may have annotations before its comment, such as
  `AFFMUX: O6 { cell = "u/ff" }`. `compile` writes them on each FASM line that the statement
  gives. A line that several statements give has the annotations of all of them, each once.
  An option without features gives no line, so its annotations are not written.
- Any other line is FASM. Its feature name leaves out the tile and site prefix. A FASM line with a
  value needs a bit range, such as `INIT[63:0] = 64'hF0`, because `=` after a name without one is an
  equation.
- Plain FASM lines are allowed anywhere outside a net.

### Nets

- A path starts at a pin, a wire or a constant. Each step after a `->` is a pin, a wire or a path
  through a site.
- `net NAME = PATH` is a net with one path. A net with more has a block, with one path on each line.
- The end of a path may be a list, such as `-> [io.O, l0.A3]`, which is a path to each end. A list
  may use several lines, with a comma after the last end.
- A pin or a constant at the start of a path is the driver of the net. A net without such a
  path names its driver with `outpin l0.AQ`.
- `inpin l0.A3` is a pin that the net must reach, and `pip TILE/SOURCE -> DESTINATION` is one
  PIP. The end of a path and its steps say the same.
- A net with a driver and `inpin` lines, but no path and no `pip`, is not routed yet. A pin on
  the node of the driver needs no path. `compile` reports the others as open, and `route` finds
  their paths.
- `net ties = 1'b1 {` gives the constant of a net whose paths all start at a wire. A net has
  one constant.
- `compile` adds the features that the chip database lists for a path through a site, and
  rejects a path without them.

A wire step stands for the one PIP in its tile that drives the wire from where the path
is. A step to another wire of the same node adds no PIP. You may leave out a PIP that is
always on if it is the only way in, and the default PIP of a wire. `compile` adds it. If
several PIPs fit a step, `compile` lists them, and you write the source wire of one of them as
a step before it. A `pip` may not pass through a site. Write a step `SITE(ENTRY -> EXIT)` instead.

### Macros and other files

A macro is a part of a design that you copy as often as you need. `compile` and
`query route --design` write out its copies first.

```
fasmpp 2
design bus for "xc7a35tcsg324-1"

import "adder.fasmpp"
import "cpu.fasmpp" as cpu

macro segment<l0> {
  inst l0 = SLICEL(SLICE_X10Y20)
  inst add = adder(SLICE_X12Y20)
  port en = INT_L_X8Y20/BYP_ALT0 {
    INT_L_X8Y20/BYP_ALT0 -> l0.A1
  }
  port q[0] = l0.AQ as q
}

inst seg = segment([SLICE_X33Y82, SLICE_X29Y82])

chain seg.count_out[3:1] -> seg.count_in[2:0]

reserve INT_L_X2Y80..INT_R_X17Y90 except [LH0, LV0]

net clk = src.AQ -> INT_L_X8Y20/SE2BEG0 ~> seg[*].en
```

- `import` adds the items of another version 2 file. The path is relative to the file with
  the statement. `as cpu` puts `cpu/` before the names of the instances, nets and macros of that
  file, but not before those inside a macro. A file that is imported again with the same prefix
  adds nothing.
- `macro` holds instances and nets as they are at one place of the device, and may copy and
  chain other macros. A copy moves by the distance in tiles from the site of the instance in
  `<l0>`. Leave the name out if the macro has only one `inst`. The new tiles must have the same
  sites and wires.
- `port NAME = PLACE`, where the place is a wire or a pin, lets a net outside join a net of the
  macro. The two become one net. `as q` gives the net of the macro a name of its own. A net outside
  must reach every input port. A port at an output pin drives its net.
- `inst` makes the copies, and a copy has no block. A list of sites is an array, with the copies
  `seg[0]`, `seg[1]` and so on. The instance `l0` of the first one is `seg[0]/l0`. A path names a
  port of a copy with `seg[0].en`, and ends at the port of every copy with `seg[*].en`.
- `chain` joins ports of each copy to ports of the next copy. Both sides have the same number
  of ports. The two ports are on one node, PIPs without bits join them, or a net outside does.
  `route` adds a net where nothing joins them.
- `~>` in a path is a gap, a part that is not known yet. `route` fills it, and `compile` reports
  it. A gap between two wires or pins of one node needs no path.
- `reserve` keeps nets and instances out of a site, a wire, or the tiles between two corners.
  A wire that is on one node with a reserved wire is reserved too. The wires after `except` stay
  free. `compile` holds the nets and instances of the same file to it, but not plain FASM lines.
  The parts of a copy may be in a reserved place, and a net may go to its ports there.

Steps place a copy from another one, so that you do not have to look up its site:

```
inst sr = stage<4, up: 1>(SLICE_X0Y124)
inst extra = stage<right: 1>(sr[3])
```

`stage<4, up: 1>(START)` makes 4 copies. The first is at the start, and each next one is one step
further. `stage<right: 1>(START)` makes one copy, one step from the start. A step is `up`, `down`,
`left` or `right` with a number. The start is a site, or an instance or copy above this line in the
same file or macro. A step counts the sites with the same type and the same place in their tile,
so it skips the tiles without one.

`elaborate` writes one file without these statements. It has the parts of every copy and the
items of every imported file in their place:

```
fasm-toolkit elaborate counter.fasmpp --chipdb chipdb.bin
```

In one file, a `reserve` would also bind the copies and the items of other files. If the design
has a copy or an `import` outside a macro, `elaborate` therefore leaves out every `reserve`.
If it leaves one out, it first checks the design as `compile` does, so that nothing is lost.

A fault in a copy names the line in the macro and the line of the copy, such as
`lib.fasmpp:7 (via inst u2 on line 16)`. With `--json`, it has the key `via`, and the key
`file` if the line is in an imported file. A macro without copies is checked where it is
written. `upgrade` does not take macros in the main file, so run `elaborate` first.

### Gaps

`route` writes the design with a path in the place of each gap (`~>`). A `chain` whose ports
nothing joins gets a net below it:

```
fasm-toolkit route bus.fasmpp --chipdb chipdb.bin --net clk --net "seg*" > routed.fasmpp
```

`--net` picks the nets by name, where `*` is any text. Without it, `route` fills every net.
The rest of the text stays as it is, comments and `import` lines too. Keep the output in the
same folder, because the paths after `import` are relative. A second `route` changes nothing.

`route` changes the main file only. It avoids what the imported files use, but an open gap or
chain in one of them is a fault. Run `route` on that file first. It fills each gap where the
file puts it, and `compile` finds a copy where that path does not hold.

- Each path has the fewest PIPs that are free, in the order of the text. It avoids the wires
  of other nets, what a `reserve` keeps, and features that give one bit two values.
- `route` moves no net to make room. If a gap has no free path, change the order of the nets,
  or write some of the steps.
- A gap in a macro is filled where the macro is written, with a path that is free in every
  copy. A `reserve` holds for that path too.
- A gap to a list or to `seg[*].en` becomes one path for each end, and a net on one line gets a block
  for them.
- In a net that has `inpin` lines but no path and no `pip`, each `inpin` that is not on the
  node of the driver is a gap too. `route` writes a path in its place.
- PIPs that need features in other tiles, such as those of a clock network, are not searched.

A gap without a path is a fault that names both ends and what is in the way. `route` then
writes nothing. From Python, call `route_design(design, device=device, nets=["clk"])`.

### Macros in synthesis and in place and route

`stub` writes a black box for each macro, so that a synthesis tool leaves it alone. Choose
`--verilog` or `--vhdl`:

```
fasm-toolkit stub bus.fasmpp --chipdb chipdb.bin --verilog > bus_stub.v
```

```verilog
(* blackbox *)
module segment (
  input en,
  output [0:0] q
);
endmodule
```

The ports `a[0]` to `a[3]` become the bus `a`, and every bit from 0 must be there. A port is an
output if the driver of its net is in the macro. A name that the language does not allow is
escaped, such as `\cpu/alu ` in Verilog and `\cpu/alu\` in VHDL. The Yosys plugin of GHDL keeps
the backslashes as part of an escaped name.

`query anchors` lists the sites where a macro can be placed:

```
fasm-toolkit query anchors segment bus.fasmpp --chipdb chipdb.bin
```

Python has both, and the sites, PIPs and ports of a macro at one of these sites:

```python
from pathlib import Path

from fasm_toolkit import Device, Hdl, anchors, footprint, load_design, stub

device = Device.open(Path("chipdb.bin"))
design = load_design(Path("bus.fasmpp"))
verilog = stub(design, device=device, hdl=Hdl.VERILOG)
site = anchors("segment", design, device=device)[0]
used = footprint("segment", design, anchor=site, device=device)
for port in used.ports:
    print(port.name, port.direction.name)
```

Everything that the macro states holds at such a site, its routes included. A gap (`~>`) or an
open pair of a `chain` has no path yet, so it does not leave a site out.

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

[tests/data/blinky.fasmpp](tests/data/blinky.fasmpp) is a complete design. `upgrade` rewrites
such a file as version 2, with the same bits and PIPs:

```
fasm-toolkit upgrade blinky.fasmpp --chipdb chipdb.bin > blinky2.fasmpp
```

It writes one path for each sink. A line of an instance becomes a setting if exactly one
setting says the same. LUT numbers do not become equations. Comments and annotations stay. `upgrade`
fails if the design has a fault, also one that version 1 does not look for, such as two features that
disagree on a bit. A file of version 2 gets the same form. An `import` line stays, and the
file that it names does not change.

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
`compile_design`, `elaborate_design`, `lift_design`, `upgrade_design`, `occupy`,
`find_routes`, `anchors`, `footprint` and `stub` take the same `Device`.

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

FASM++ has instances, routed nets, macros and gaps that `route` fills. Low-level bitstream
hooks are planned.
