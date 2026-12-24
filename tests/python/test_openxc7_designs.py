"""Compare output with openXC7/fasm on openXC7 designs, using recorded digests."""

import csv
import hashlib
import lzma
from pathlib import Path

import pytest
from conftest import DATA_DIR

import fasm_toolkit.old_fasm as fasm
from fasm_toolkit import parse_file

_DESIGNS = DATA_DIR / "openxc7"


def _digest(text: str) -> str:
    return hashlib.sha256(text.encode()).hexdigest()


def _reference_digests() -> list[dict[str, str]]:
    with (_DESIGNS / "sha256.csv").open(encoding="utf-8", newline="") as file:
        return list(csv.DictReader(file))


@pytest.mark.parametrize("expected", _reference_digests(), ids=lambda row: row["file"])
def test_output_matches_openxc7(expected: dict[str, str], tmp_path: Path) -> None:
    path = _DESIGNS / expected["file"]
    if path.suffix == ".xz":
        unpacked = tmp_path / path.stem
        unpacked.write_bytes(lzma.decompress(path.read_bytes()))
        path = unpacked
    lines = fasm.parse_fasm_filename(path)
    merged = fasm.output.merge_and_sort(lines)
    assert {
        "file": expected["file"],
        "default": _digest(fasm.fasm_tuple_to_string(lines)),
        "canonical": _digest(fasm.fasm_tuple_to_string(lines, canonical=True)),
        "merged": _digest(fasm.fasm_tuple_to_string(merged)),
    } == expected
    file = parse_file(path)
    assert _digest(file.to_string()) == expected["default"]
    assert _digest(file.to_string(canonical=True)) == expected["canonical"]
