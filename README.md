# fasm-toolkit

A modern parser and manipulation toolkit for the [FPGA Assembly (FASM)](https://fasm.readthedocs.io/) format.

It is a clean-room successor to the reference [`fasm`](https://github.com/chipsalliance/fasm) library. The core parser is built on [Lark](https://github.com/lark-parser/lark), and all manipulation happens on a small, typed intermediate representation (IR). Output is byte-for-byte compatible with the reference library (verified by the parity tests).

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

## Pipeline

The library follows a `parse -> IR -> manipulate -> emit` flow.

```python
from fasm_toolkit import parse_string

fasm = parse_string("CLB.A[3:0] = 4'b1010")

# Manipulate on the IR.
just_clb = fasm.with_feature_prefix("CLB")

# Emit. Default form preserves value formats, annotations, and comments.
print(fasm.to_string())  # CLB.A[3:0] = 4'b1010
print(fasm.to_string(canonical=True))  # CLB.A[1] / CLB.A[3], one bit per line
```

## The IR

The IR is a set of immutable, typed dataclasses in `fasm_toolkit.ir`.

- `FasmFile` is an ordered collection of `FasmLine` with manipulation helpers.
- `FasmLine` carries an optional `SetFeature`, a tuple of `Annotation`, and an optional comment.
- `SetFeature` is a feature name with an optional `Address` and optional `FeatureValue`.
- `FeatureValue` keeps the value together with the `ValueFormat` it was written in, so a parsed file round-trips back to equal IR.

A feature with no value (`feature`) is an implicit set-to-one and is modelled as `SetFeature.value is None`, which is what keeps it distinct from the explicit `feature = 1`.

## Manipulating a file

`FasmFile` is immutable; every helper returns a new file.

```python
fasm.features()  # iterate over SetFeature objects
fasm.with_feature_prefix("CLB")  # keep features under a prefix
fasm.filter(predicate)  # keep lines matching a predicate
fasm.without_comments()  # drop comments
fasm.canonical()  # canonical (one set bit per line) form
fasm.merged()  # group, merge bit ranges, and sort
```

## Using the `fasm` interface

Replace `import fasm` and `import fasm.output` with the single import below.
The adapter uses the reference field names and accepts iterators of FASM lines.

```python
from fasm_toolkit import compat as fasm
lines = fasm.parse_fasm_filename("top.fasm")
merged = fasm.output.merge_and_sort(lines)
print(fasm.fasm_tuple_to_string(merged), end="")
```

The adapter also provides `parse_fasm_string`, `canonical_features`,
`fasm_line_to_string` and `output.merge_features`. To emit sorted, unique set
bits, pass `canonical=True` to `fasm_tuple_to_string`.

As in [openXC7/fasm](https://github.com/openXC7/fasm), `output.merge_and_sort`
can repeat a comment group and its attached feature when another group starts.
The native `FasmFile.merged()` keeps each comment group once.

## Speed

These times compare `fasm_toolkit.compat` with [openXC7/fasm](https://github.com/openXC7/fasm)
at commit `2f57ccb`. That package has a compiled ANTLR parser and a pure-Python
textX parser. The designs are openXC7 CI outputs, stored in `tests/data/openxc7`.

Parsing one file, without import time (median of 7 runs):

| Design | Lines | ANTLR | fasm-toolkit | Speed-up |
|---|---:|---:|---:|---:|
| LiteX DDR, Arty S7 | 171,682 | 0.79 s | 0.39 s | 2.0x |
| LiteX DDR, Kintex-7 | 285,188 | 1.34 s | 0.61 s | 2.2x |
| LiteX Linux, VC707 | 371,339 | 1.77 s | 0.84 s | 2.1x |
| Sonata Linux | 859,472 | 4.33 s | 2.12 s | 2.0x |
| CDC6000, VC707 | 1,708,572 | 8.66 s | 4.75 s | 1.8x |

FASM to bitstream with prjxray's `fasm2frames` and `xc7frames2bit`, with import
time (median of 5 runs, textX 1 run):

| Design | textX | ANTLR | fasm-toolkit |
|---|---:|---:|---:|
| LiteX DDR, Arty S7 | 21.5 s | 3.22 s | 2.84 s |
| LiteX DDR, Kintex-7 | 31.9 s | 5.44 s | 4.82 s |
| LiteX Linux, VC707 | 45.9 s | 7.72 s | 7.12 s |
| Sonata Linux | 105.1 s | 12.95 s | 10.82 s |
| CDC6000, VC707 | 225.0 s | 38.78 s | 35.50 s |

All three parsers gave identical frames and bitstream data. The times are from
CPython 3.11 on Linux with a Ryzen 9 7950X.

ANTLR is faster in two cases:

- **Many assignments.** In generated files, ANTLR was faster above about 17%
  assignment lines, and twice as fast when every line was an assignment. The
  five designs above have 3% to 5%.
- **Small files.** fasm-toolkit takes about 45 ms longer to import, so the
  617-line Blinky design took 0.24 s to reach a bitstream, against 0.19 s.

## Command line

```
fasm-toolkit format FILE         # reformat, preserving intent
fasm-toolkit canonicalize FILE   # canonical form, sorted and de-duplicated
fasm-toolkit merge FILE          # merge bit ranges and sort
fasm-toolkit parse FILE          # dump the IR for inspection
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

This first release is a faithful, modern core. The IR is designed so a future
FASM++ superset (macros, grouping, low-level bitstream hooks that compile down
to plain FASM) can be added without disturbing the existing data model.
