# fasm-toolkit

A modern parser and manipulation toolkit for the [FPGA Assembly (FASM)](https://fasm.readthedocs.io/) format.

The parser is built on [Lark](https://github.com/lark-parser/lark). Every operation works on one set of typed, immutable lines. The package can also replace openXC7's [`fasm`](https://github.com/openXC7/fasm) package, with the same output.

## Installation

The command and the library install from the Git repository. fasm-toolkit is not
on PyPI until the first release is published.

```
uv tool install git+https://github.com/KelvinChung2000/fasm-toolkit   # command
pip install git+https://github.com/KelvinChung2000/fasm-toolkit       # library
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
| LiteX DDR, Arty S7 | 171,682 | 0.83 s | 0.42 s | 2.0x |
| LiteX DDR, Kintex-7 | 285,188 | 1.40 s | 0.70 s | 2.0x |
| LiteX Linux, VC707 | 371,339 | 1.88 s | 0.96 s | 2.0x |
| Sonata Linux | 859,472 | 4.54 s | 2.46 s | 1.8x |
| CDC6000, VC707 | 1,708,572 | 9.08 s | 5.22 s | 1.7x |

FASM to bitstream with prjxray's `fasm2frames` and `xc7frames2bit`, with import
time (median of 5 runs, textX 1 run):

| Design | textX | ANTLR | fasm-toolkit |
|---|---:|---:|---:|
| LiteX DDR, Arty S7 | 22.4 s | 3.43 s | 3.00 s |
| LiteX DDR, Kintex-7 | 32.0 s | 5.66 s | 5.01 s |
| LiteX Linux, VC707 | 45.8 s | 7.99 s | 7.19 s |
| Sonata Linux | 103.4 s | 13.29 s | 10.91 s |
| CDC6000, VC707 | 223.7 s | 39.40 s | 36.02 s |

All three parsers gave identical frames and bitstream data. The times are from
CPython 3.11 on Linux with a Ryzen 9 7950X.

ANTLR is faster in two cases:

- **Many assignments.** In generated files, ANTLR was faster above about 18%
  assignment lines, and 1.8x as fast when every line was an assignment. The
  five designs above have 3% to 5%.
- **Small files.** fasm-toolkit takes about 45 ms longer to import, so the
  617-line Blinky design took 0.26 s to reach a bitstream, against 0.20 s.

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
