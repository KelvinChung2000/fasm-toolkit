"""Compare output with the reference ``fasm`` package in a sibling checkout."""

import os
import subprocess
from pathlib import Path

import pytest
from conftest import EXAMPLES, example

import fasm_toolkit.old_fasm as fasm
from fasm_toolkit import parse_file

_SIBLING_PYTHON = (
    Path(__file__).resolve().parents[2] / "fasm" / ".venv" / "bin" / "python"
)
_REQUIRED_PYTHON = os.environ.get("FASM_REFERENCE_PYTHON")
_ORIGINAL_PYTHON = Path(_REQUIRED_PYTHON) if _REQUIRED_PYTHON else _SIBLING_PYTHON

_SNIPPET = """
import sys
import fasm
import fasm.parser
canonical = sys.argv[2] == "1"
lines = list(fasm.parser.parse_fasm_filename(sys.argv[1]))
if sys.argv[3] == "1":
    import fasm.output
    lines = fasm.output.merge_and_sort(lines)
sys.stdout.write(fasm.fasm_tuple_to_string(lines, canonical=canonical))
"""


def _reference_output(path: Path, *, canonical: bool, merged: bool = False) -> str:
    if not _ORIGINAL_PYTHON.exists():
        if _REQUIRED_PYTHON:
            pytest.fail(f"FASM_REFERENCE_PYTHON={_REQUIRED_PYTHON} does not exist")
        pytest.skip(f"reference fasm interpreter not found at {_ORIGINAL_PYTHON}")
    flags = [str(int(canonical)), str(int(merged))]
    return subprocess.check_output(
        [_ORIGINAL_PYTHON, "-c", _SNIPPET, path, *flags], text=True
    )


@pytest.mark.parametrize("name", EXAMPLES)
def test_canonical_output_matches_reference(name: str) -> None:
    path = example(name)
    reference = _reference_output(path, canonical=True)
    ours = parse_file(path).to_string(canonical=True)
    assert ours == reference


@pytest.mark.parametrize("name", EXAMPLES)
def test_default_output_matches_reference(name: str) -> None:
    path = example(name)
    reference = _reference_output(path, canonical=False)
    ours = parse_file(path).to_string()
    assert ours == reference


@pytest.mark.parametrize(
    "source",
    [
        "B.x[3]\nA.y\nB.x[1] = 0\nB.x[0]",
        "# lead\nT.B\n# next\nT.A",
        'A #\n{ x = "v" } # note\nB[1]\nB[0]',
    ],
)
def test_merged_output_matches_reference(tmp_path: Path, source: str) -> None:
    path = tmp_path / "input.fasm"
    path.write_text(source, encoding="utf-8")
    reference = _reference_output(path, canonical=False, merged=True)
    merged = fasm.output.merge_and_sort(fasm.parse_fasm_filename(path))
    assert fasm.fasm_tuple_to_string(merged) == reference
