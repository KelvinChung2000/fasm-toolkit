# fasm-toolkit

A modern parser and manipulation toolkit for the FPGA Assembly (FASM) format.

The parser and the writer are a Rust crate that other Rust tools can use. Every
operation works on one set of typed, immutable lines. It replaces the original
[`fasm`](https://github.com/chipsalliance/fasm) package. Code written for that
package can import [`fasm_toolkit.old_fasm`](api.md#moving-from-fasm) instead.

## Pipeline

Parse a file, change it and write it back.

```python
from fasm_toolkit import parse_string

fasm = parse_string("CLB.A[3:0] = 4'b1010")
print(fasm.to_string(canonical=True))  # CLB.A[1] / CLB.A[3], one bit per line
```

## Command line

```
fasm-toolkit format FILE         # reformat FASM or FASM++, preserving intent
fasm-toolkit format --check FILE # exit with code 1 if format would change the file
fasm-toolkit canonicalize FILE   # canonical form, sorted and de-duplicated
fasm-toolkit merge FILE          # merge bit ranges and sort
fasm-toolkit parse FILE          # print the parsed lines for inspection
```

Add `-v` (info) or `-vv` (debug) to route logs to stderr; data always goes to
stdout so commands stay pipeable.

## FASM builder

Beyond parsing, the toolkit ships an embedded Python DSL for *writing* and
*editing* FASM. Macros are functions, repetition is a `for` loop, and an
optional layer maps features to a real bitstream. See the [cookbook](cookbook.md).

```python
from fasm_toolkit import FasmBuilder

b = FasmBuilder()
with b.scope("TILE_X0Y0"):
    b.set("LUT.INIT", 0xABCD, width=16)
print(b.build().to_string())  # TILE_X0Y0.LUT.INIT[15:0] = 16'hABCD
```

```{toctree}
:maxdepth: 2
:caption: Contents

cookbook
api
```
