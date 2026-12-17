"""Lifting nextpnr FASM to FASM++."""

import lzma
import os
from pathlib import Path

import pytest
from conftest import DATA_DIR
from typer.testing import CliRunner

from fasm_toolkit import (
    Device,
    FasmFile,
    FasmValidationError,
    PipId,
    PipKind,
    PrjxrayDevice,
    compile_design,
    lift_design,
    parse_design,
    parse_design_file,
    parse_string,
)
from fasm_toolkit.cli import app

_DATABASE = os.environ.get("PRJXRAY_ARTIX7_DB")
_PART = "xc7a35tcsg324-1"

_HEADER = 'fasmpp 1\ndesign "top" part "part-1"\n'

_FASM = """\
# nextpnr-himbaechel
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
# routing for net unrouted
# routing for net q
INT_X0Y0.C.B
INT_X0Y0.B.A
"""

_FASMPP = f"""\
{_HEADER}
inst "SLICE_X2Y0" SLICEL at SLICE_X2Y0 {{
  AFF.ZINI
}}

inst "SLICE_X3Y0" SLICEL at SLICE_X3Y0 {{
}}

INT_X0Y0.LUT.INIT[0]

net "q" {{
  outpin "SLICE_X2Y0" AQ
  inpin "SLICE_X3Y0" AX
  pip INT_X0Y0 A -> B
  pip INT_X0Y0 B -> C
}}
"""


def test_nextpnr_fasm_becomes_instances_and_nets(device: Device) -> None:
    design = lift_design(parse_string(_FASM), device=device, name="top")
    assert design.to_string() == _FASMPP


def test_cli_lift(database: Path, tmp_path: Path) -> None:
    path = tmp_path / "top.fasm"
    path.write_text(_FASM, encoding="utf-8")
    command = ["lift", str(path), "--database", str(database), "--part", "part-1"]
    assert CliRunner().invoke(app, command).stdout == _FASMPP


@pytest.mark.parametrize(
    ("features", "statements"),
    [
        (
            "INT_X0Y0.B.A\nINT_X0Y0.CLK_IN.LUT_OUT\n",
            [
                'net "n@SLICE_X2Y0.AQ" {',
                '  outpin "SLICE_X2Y0" AQ',
                "  pip INT_X0Y0 A -> B",
                'net "n@SLICE_X3Y0.A" {',
                '  outpin "SLICE_X3Y0" A',
                '  inpin "BUFHCE_X1Y13" I',
                "  pip INT_X0Y0 LUT_OUT -> CLK_IN",
            ],
        ),
        (
            "INT_X0Y0.SPINE.CLK_OUT\n"
            "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE\n"
            "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE\n",
            [
                'net "n" {',
                '  outpin "SLICE_X3Y0" A',
                "  pip INT_X0Y0 LUT_OUT -> CLK_IN",
                "  pip INT_X0Y0 CLK_IN -> CLK_OUT",
                "  pip INT_X0Y0 CLK_OUT -> SPINE",
            ],
        ),
        (
            "INT_X0Y0.C.B\n",
            [
                'net "n" vcc {',
                '  inpin "SLICE_X3Y0" AX',
                "  pip INT_X0Y0 VCC -> B",
                "  pip INT_X0Y0 B -> C",
            ],
        ),
        ("INT_X0Y0.LONG1.LONG0\n", ["INT_X0Y0.LONG1.LONG0"]),
        (
            "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
            ["INT_X0Y0.LONG1.LONG0", "INT_X0Y0.LONG0.LONG1"],
        ),
    ],
    ids=[
        "one net per driver",
        "permanent PIP and route-through",
        "default PIP",
        "no driver",
        "loop",
    ],
)
def test_routing_group(device: Device, features: str, statements: list[str]) -> None:
    file = parse_string(f"# routing for net n\n{features}")
    design = lift_design(file, device=device, name="top")
    text = design.to_string()
    start = min(text.index(line) for line in statements)
    lines = [line for line in text[start:].splitlines() if line not in ("", "}")]
    assert lines == statements
    assert parse_design(text) == design


def test_fasm_without_net_comments_is_rejected(device: Device) -> None:
    with pytest.raises(FasmValidationError, match="names a net"):
        lift_design(parse_string("INT_X0Y0.B.A\n"), device=device, name="top")


@pytest.mark.parametrize(
    "text",
    [
        "A\n",
        _HEADER,
        'A # note\nB = 1 { x = "y" }\n\nnet "a\\\\\\"b" gnd {\n}\n\nC\nD\n',
        _FASMPP,
    ],
)
def test_written_design_parses_to_the_same_design(text: str) -> None:
    design = parse_design(text)
    assert parse_design(design.to_string()) == design
    assert design.to_string() == text


def _nextpnr_fasm(name: str) -> FasmFile:
    path = DATA_DIR / "openxc7" / f"{name}.fasm.xz"
    return parse_string(lzma.decompress(path.read_bytes()).decode())


@pytest.mark.skipif(_DATABASE is None, reason="PRJXRAY_ARTIX7_DB is not set")
def test_blinky_lifts_to_the_example() -> None:
    assert _DATABASE is not None
    device = PrjxrayDevice.load(Path(_DATABASE), part=_PART)
    file = _nextpnr_fasm("blinky-digilent-arty")
    design = lift_design(file, device=device, name="blinky")
    assert design == parse_design_file(DATA_DIR / "blinky.fasmpp")


@pytest.mark.skipif(_DATABASE is None, reason="PRJXRAY_ARTIX7_DB is not set")
def test_sonata_lifts_and_compiles_to_the_same_bits() -> None:
    assert _DATABASE is not None
    device = PrjxrayDevice.load(Path(_DATABASE), part=_PART)
    file = _nextpnr_fasm("sonata-linux")
    design = lift_design(file, device=device, name="sonata")
    assert parse_design(design.to_string()) == design

    original = set(file.canonical().features())
    compiled = set(compile_design(design, device=device).canonical().features())
    assert original <= compiled
    for feature in compiled - original:
        pip = device.resolve(feature)
        assert isinstance(pip, int)
        assert device.kind(PipId(pip)) in (PipKind.ALWAYS, PipKind.DEFAULT)
