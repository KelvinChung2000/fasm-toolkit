<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/KelvinChung2000/fasm-toolkit/master/docs/_static/wordmark-dark.svg">
    <img alt="fasm-toolkit" src="https://raw.githubusercontent.com/KelvinChung2000/fasm-toolkit/master/docs/_static/wordmark-light.svg" height="88">
  </picture>
</h1>

A modern parser and manipulation toolkit for the [FPGA Assembly (FASM)](https://fasm.readthedocs.io/) format.

The parser is built on [Lark](https://github.com/lark-parser/lark). Every operation works on one set of typed, immutable lines. The package can also replace openXC7's [`fasm`](https://github.com/openXC7/fasm) package, with the same output.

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
file[10:20]  # a slice is also a FasmFile
```

The lines are typed named tuples, so a type checker knows every field:

- `FasmLine` has `set_feature`, `annotations` and `comment`. Absent parts are `None`.
- `SetFasmFeature` has `feature`, `start`, `end`, `value` and `value_format`. Its
  `address` property gives the bit range as one `Address`.
- `Annotation` has `name` and `value`, where `value` keeps its escapes as written.
  Use `text` to read it without escapes, and `Annotation.from_text` to build one.

A feature written without a value has `value=1` and `value_format=None`, which
keeps `feature` distinct from `feature = 1`.

To write or edit FASM from Python, see the [cookbook](docs/cookbook.md).

## Configuration bits

`assemble` turns FASM features into the configuration bits they set and clear,
checked for conflicts, for any FPGA architecture. Pass a resolver, a function
that looks up one feature bit in your database and returns its bit positions.

```python
from fasm_toolkit import FeatureBits, UnknownFeatureError, assemble, parse_string

DATABASE = {
    ("X0Y0.MUX.A", 0): FeatureBits(set_bits=[0], cleared_bits=[1]),
    ("X0Y0.INIT", 0): FeatureBits(set_bits=[8]),
    ("X0Y0.INIT", 1): FeatureBits(set_bits=[9]),
}


def resolve(name: str, index: int) -> FeatureBits[int]:
    if (name, index) not in DATABASE:
        raise UnknownFeatureError("not in the database")
    return DATABASE[name, index]


file = parse_string("X0Y0.MUX.A\nX0Y0.INIT[1:0] = 2'b10")
bits = assemble(file.features(), resolve)

print(sorted(bits.set_bits), sorted(bits.cleared_bits))  # [0, 9] [1]
```

`assemble` calls `resolve(name, index)` once for each feature bit that is 1.
Here it calls `resolve("X0Y0.MUX.A", 0)` and `resolve("X0Y0.INIT", 1)`, and
skips `X0Y0.INIT[0]` because its value is 0. A feature without an address has
index 0.

`set_bits` holds the configuration bits a feature needs at 1, and `cleared_bits`
the bits it needs at 0. Selecting input A of the mux sets bit 0 and needs bit 1
at 0, because a 1 there selects another input. `assemble` uses `cleared_bits` to
find conflicts. A bitstream that starts with every bit at 0 only needs `set_bits`
written:

```python
bitstream = bytearray(2)
for position in bits.set_bits:
    byte, offset = divmod(position, 8)
    bitstream[byte] |= 1 << offset
print(bitstream.hex())  # 0102
```

To patch a bitstream that is not all 0, also clear each bit in `cleared_bits`.

A bit position can be any hashable value, such as `(frame, word, bit)`. The
resolver handles tile names and aliases, and your code writes the bitstream.

`assemble` raises `UnknownFeatureError` with the features that the resolver
rejected and its reasons. It raises `FasmAssemblyError` when one feature sets a
bit that another clears.

## Replacing the `fasm` package

Replace `import fasm` and `import fasm.output` with one import:

```python
import fasm_toolkit as fasm

lines = fasm.parse_fasm_filename("top.fasm")
merged = fasm.output.merge_and_sort(lines)
print(fasm.fasm_tuple_to_string(merged), end="")
```

Functions, line types and field names match, with these differences:

- Parsing returns a `FasmFile` rather than a list.
- Invalid input raises a subclass of `FasmError`, where `fasm` raises
  `Exception` or `AssertionError`.
- `output.merge_and_sort` can write a comment group twice, as `fasm` does.
  `FasmFile.merged()` writes it once.

## Speed

These times compare fasm-toolkit with [openXC7/fasm](https://github.com/openXC7/fasm)
at commit `2f57ccb`. That package has a compiled ANTLR parser and a pure-Python
textX parser. The designs are openXC7 CI outputs, stored in `tests/data/openxc7`.

Parsing one file, without import time (median of 7 runs):

| Design | Lines | ANTLR | fasm-toolkit | Speed-up |
|---|---:|---:|---:|---:|
| LiteX DDR, Arty S7 | 171,682 | 0.85 s | 0.34 s | 2.5x |
| LiteX DDR, Kintex-7 | 285,188 | 1.47 s | 0.50 s | 2.9x |
| LiteX Linux, VC707 | 371,339 | 1.96 s | 0.68 s | 2.9x |
| Sonata Linux | 859,472 | 4.78 s | 1.58 s | 3.0x |
| CDC6000, VC707 | 1,708,572 | 9.52 s | 3.37 s | 2.8x |

FASM to bitstream with prjxray's `fasm2frames` and `xc7frames2bit`, with import
time (median of 5 runs, textX 1 run):

| Design | textX | ANTLR | fasm-toolkit |
|---|---:|---:|---:|
| LiteX DDR, Arty S7 | 22.4 s | 3.43 s | 2.90 s |
| LiteX DDR, Kintex-7 | 32.0 s | 5.63 s | 4.72 s |
| LiteX Linux, VC707 | 45.8 s | 8.26 s | 6.90 s |
| Sonata Linux | 103.4 s | 13.58 s | 10.49 s |
| CDC6000, VC707 | 223.7 s | 41.15 s | 34.86 s |

All three parsers gave identical frames and bitstream data. The times are from
CPython 3.11 on Linux with a Ryzen 9 7950X.

Garbage collection is paused for the whole process during a parse, because a
parse creates many objects and frees almost none.

ANTLR is faster in two cases:

- **Many assignments.** In generated files, ANTLR was faster above about 23%
  assignment lines, and 1.8x as fast when every line was an assignment. The
  five designs above have 3% to 5%.
- **Small files.** fasm-toolkit takes about 45 ms longer to import, so the
  617-line Blinky design took 0.25 s to reach a bitstream, against 0.20 s.

## Command line

```
fasm-toolkit format FILE         # reformat, preserving intent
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
uv sync --extra docs && uv run sphinx-build -b html docs docs/_build/html  # docs
```

Install the git hooks with `uv run pre-commit install`.

With Nix, `nix develop` opens a shell with the dependencies, `pytest`, `ruff` and
`ty`. `nix flake check` builds the package and runs the test suite.

The parity tests in `tests/test_parity.py` compare output against a reference
`fasm` checkout in a sibling `../fasm` directory and are skipped when it is not
present.

`tests/test_openxc7_designs.py` compares output on 13 openXC7 files with digests
recorded from openXC7/fasm, so it needs no checkout. It takes about 50 s and
1.5 GB of memory. To skip it, pass `--ignore tests/test_openxc7_designs.py`.

## Releasing

Releases are automated with
[release-please](https://github.com/googleapis/release-please) and published to
PyPI by GitHub Actions:

- Commits to `master` use [Conventional Commits](https://www.conventionalcommits.org/)
  (`feat:`, `fix:`, ...). release-please opens and maintains a release PR with the
  next version and changelog.
- Merging that PR tags the release, which triggers a build (`uv build`) and
  publish (`uv publish`) to PyPI.
- The version is derived from the git tag by `hatch-vcs`, so it never needs to be
  edited by hand.

Publishing uses a PyPI
[trusted publisher](https://docs.pypi.org/trusted-publishers/) for
`release-please.yml`, so it needs no token. release-please needs *Allow GitHub
Actions to create and approve pull requests*, under *Settings > Actions >
General*. The release workflow can also be run manually via
*workflow_dispatch* to publish the latest tag.

## Status and roadmap

A future FASM++ superset (macros, grouping, low-level bitstream hooks that
compile down to plain FASM) is planned on the same line types.
