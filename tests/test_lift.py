"""Lifting nextpnr FASM to FASM++."""

from pathlib import Path

import pytest
from conftest import DATA_DIR
from typer.testing import CliRunner

from fasm_toolkit import (
    Device,
    FasmValidationError,
    Header,
    UnknownNameError,
    Version,
    compile_design,
    lift_design,
    parse_design,
    parse_string,
)
from fasm_toolkit.cli import app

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

_STAMP = '{ part = "part-b" }\n# routing for net q\n'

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


@pytest.mark.parametrize("options", [[], ["--part", "part-1"]])
def test_cli_lift(chipdb: Path, tmp_path: Path, options: list[str]) -> None:
    path = tmp_path / "top.fasm"
    path.write_text(_FASM, encoding="utf-8")
    command = ["lift", str(path), "--chipdb", str(chipdb), *options]
    assert CliRunner().invoke(app, command).stdout == _FASMPP


def test_lifted_design_compiles_to_the_same_fasm(source_first: Device) -> None:
    text = """\
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
X0Y0.Q.OUT
X1Y0.IN.I0
"""
    file = parse_string(text.replace("X0Y0.Q", "# routing for net q\nX0Y0.Q"))
    design = lift_design(file, device=source_first, name="top", part="part-b")
    assert design.header == Header(version=Version.V1, name="top", part="part-b")
    assert parse_design(design.to_string()) == design
    compiled = compile_design(design, device=source_first)
    assert compiled.canonical() == parse_string(text).canonical()


@pytest.mark.parametrize(
    ("part", "error", "message"),
    [
        (None, FasmValidationError, "serves part-a, part-b. Pass one of them"),
        ("part-1", UnknownNameError, "no part 'part-1'. It serves part-a, part-b"),
    ],
)
def test_part_of_the_fasm_must_be_known(
    source_first: Device, part: str | None, error: type[Exception], message: str
) -> None:
    file = parse_string("# routing for net n\n")
    with pytest.raises(error, match=message):
        lift_design(file, device=source_first, name="top", part=part)


@pytest.mark.parametrize(
    ("text", "options", "exit_code", "output"),
    [
        (_FASM, [], 1, "the device serves part-a, part-b"),
        (f"{_STAMP}X0Y0.Q.OUT\n", [], 0, 'design "top" part "part-b"\n'),
        (
            f"{_STAMP}X0Y0.Q.OUT\n",
            ["--part", "part-a"],
            1,
            "the FASM is for part 'part-b', not 'part-a'",
        ),
    ],
)
def test_cli_lift_of_a_device_with_two_parts(
    source_first_chipdb: Path,
    tmp_path: Path,
    text: str,
    options: list[str],
    exit_code: int,
    output: str,
) -> None:
    path = tmp_path / "top.fasm"
    path.write_text(text, encoding="utf-8")
    command = ["lift", str(path), "--chipdb", str(source_first_chipdb), *options]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == exit_code
    assert output in result.output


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
        (DATA_DIR / "blinky.fasmpp").read_text(encoding="utf-8"),
    ],
    ids=["feature", "header", "every line", "small design", "blinky"],
)
def test_written_design_parses_to_the_same_design(text: str) -> None:
    design = parse_design(text)
    assert parse_design(design.to_string()) == design
    assert design.to_string() == text
