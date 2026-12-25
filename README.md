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
takes 61% to 65% longer than `parse_file` on the designs [below](#speed).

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
(median of 7 runs). fasm-toolkit is at commit `0994af8`, which has the Rust parser. The
designs are in `tests/data/openxc7`.

| Design | Lines | ANTLR | fasm-toolkit | Speed-up |
|---|---:|---:|---:|---:|
| LiteX DDR, Arty S7 | 171,682 | 1.01 s | 0.15 s | 6.7x |
| LiteX DDR, Kintex-7 | 285,188 | 1.66 s | 0.25 s | 6.7x |
| LiteX Linux, VC707 | 371,339 | 2.19 s | 0.33 s | 6.6x |
| Sonata Linux | 859,472 | 5.25 s | 0.76 s | 6.9x |
| CDC6000, VC707 | 1,708,572 | 10.19 s | 1.49 s | 6.9x |

The times are from CPython 3.13 on Linux with a Core Ultra 7 155H.

Garbage collection is paused for the whole process during a parse, because a
parse creates many objects and frees almost none.

The `fasm` package is faster on small files, because fasm-toolkit takes about 45 ms longer
to import. To start Python, read the 617-line Blinky design and format it takes 74 ms with
fasm-toolkit and 36 ms with `fasm`.

## Command line

```
fasm-toolkit format FILE         # reformat, preserving intent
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
uv run --group docs sphinx-build -b html docs docs/_build/html  # docs
```

A build needs a [Rust toolchain](https://rustup.rs), version 1.93 or later. `uv sync` and `uv run` build
the native module again when a Rust file changes.

Install the git hooks with `uv run pre-commit install`.

With Nix, `nix develop` opens a shell with the dependencies, the Rust toolchain,
`maturin`, `pytest`, `ruff` and `ty`. Run `maturin develop` in a virtual
environment there to build the native module. `nix flake check` builds the package and runs the test suite.

All tests are in `tests`. `tests/python` has the tests of the Python package, `tests/rust`
is a crate with the tests of the Rust crates and `tests/data` has the files that the tests read.

The parity tests in `tests/python/test_parity.py` compare output with the reference `fasm`
package. Set `FASM_REFERENCE_PYTHON` to a Python interpreter that has `fasm` installed.
Without it, the tests use `../fasm/.venv/bin/python`, and are skipped when that is absent.

`tests/python/test_openxc7_designs.py` compares output on 13 real designs with digests
recorded from the `fasm` package, so it needs no checkout. It takes about 35 s and
2 GB of memory. To skip it, pass `--ignore tests/python/test_openxc7_designs.py`.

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

## Related projects

- [eisenjoch](https://github.com/KelvinChung2000/Eisenjoch) places and routes a design, and writes FASM.
- [fasmpp](https://github.com/KelvinChung2000/fasmpp) compiles FASM++, a language for placed and routed
  designs, to FASM.
