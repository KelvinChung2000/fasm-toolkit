"""Lifting nextpnr FASM to FASM++."""

from pathlib import Path

import pytest
from conftest import load_text
from typer.testing import CliRunner

from fasm_toolkit import (
    DesignError,
    Device,
    FasmValidationError,
    Header,
    UnknownNameError,
    Version,
    compile_design,
    lift_design,
    parse_string,
    write_design,
)
from fasm_toolkit.cli import app

_FASM = """\
# nextpnr-himbaechel
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
# routing for net unrouted
# routing for net q
INT_X0Y0.C.B
INT_X0Y0.B.A
"""

_PROGRAM = """\
design top for "part-1"

SLICE_X2Y0 {
  AFF.ZINI = ON
}
SLICE_X3Y0 {}

INT_X0Y0.LUT.INIT[0]

q = SLICE_X2Y0.AQ -> INT_X0Y0/B -> SLICE_X3Y0.AX
"""

_CONFLICT = "INT_X0Y0.CLOCK.RISING\nINT_X0Y0.CLOCK.FALLING\n# routing for net q\n"

_STAMP = '{ part = "part-b" }\n# routing for net q\n'


def test_nextpnr_fasm_becomes_cells_and_paths(device: Device) -> None:
    design = lift_design(parse_string(_FASM), device=device, name="top")
    assert write_design(design, device=device).text == _PROGRAM


@pytest.mark.parametrize("options", [[], ["--part", "part-1"]])
def test_cli_lift(chipdb: Path, tmp_path: Path, options: list[str]) -> None:
    path = tmp_path / "top.fasm"
    path.write_text(_FASM, encoding="utf-8")
    command = ["lift", str(path), "--chipdb", str(chipdb), *options]
    assert CliRunner().invoke(app, command).stdout == _PROGRAM


def test_design_that_does_not_compile_is_an_error(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    with pytest.raises(DesignError, match="disagree on bit 53"):
        lift_design(parse_string(_CONFLICT), device=device, name="top")
    path = tmp_path / "top.fasm"
    path.write_text(_CONFLICT, encoding="utf-8")
    result = CliRunner().invoke(app, ["lift", str(path), "--chipdb", str(chipdb)])
    assert (result.exit_code, result.stdout) == (1, "")
    assert "Correct these faults in the FASM" in result.stderr
    assert "disagree on bit 53" in result.stderr


def test_cli_lift_lists_the_names_that_change(chipdb: Path, tmp_path: Path) -> None:
    path = tmp_path / "top.fasm"
    path.write_text(_FASM.replace("net q", "net SLICE_X2Y0"), encoding="utf-8")
    result = CliRunner().invoke(app, ["lift", str(path), "--chipdb", str(chipdb)])
    assert result.stdout == _PROGRAM.replace("q = ", "")
    assert result.stderr == "'SLICE_X2Y0' is now 'SLICE_X2Y0.AQ'\n"


def test_lifted_design_compiles_to_the_same_fasm(
    source_first: Device, tmp_path: Path
) -> None:
    text = """\
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
X0Y0.Q.OUT
X1Y0.IN.I0
"""
    file = parse_string(text.replace("X0Y0.Q", "# routing for net q\nX0Y0.Q"))
    design = lift_design(file, device=source_first, name="top", part="part-b")
    assert design.header == Header(version=Version.V2, name="top", part="part-b")
    written = write_design(design, device=source_first).text
    assert load_text(written, folder=tmp_path, device=source_first) == design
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
        (f"{_STAMP}X0Y0.Q.OUT\n", [], 0, 'design top for "part-b"\n'),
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
            "BUFHCE_X1Y13 {}\nSLICE_X2Y0 {}\nSLICE_X3Y0 {}\n\n"
            "`n@SLICE_X2Y0.AQ` = SLICE_X2Y0.AQ -> INT_X0Y0/B\n"
            "`n@SLICE_X3Y0.A` = SLICE_X3Y0.A -> BUFHCE_X1Y13.I\n",
        ),
        (
            "INT_X0Y0.SPINE.CLK_OUT\n"
            "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE\n"
            "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE\n",
            "SLICE_X3Y0 {}\n\nn = SLICE_X3Y0.A -> BUFHCE_X1Y13.I -> BUFHCE_X1Y13.O "
            "-> INT_X0Y0/SPINE\n",
        ),
        (
            "INT_X0Y0.C.B\n",
            "SLICE_X3Y0 {}\n\nn = 1'b1 -> INT_X0Y0/B -> SLICE_X3Y0.AX\n",
        ),
        ("INT_X0Y0.LONG1.LONG0\n", "INT_X0Y0.LONG1.LONG0\n"),
        (
            "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
            "INT_X0Y0.LONG1.LONG0\nINT_X0Y0.LONG0.LONG1\n",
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
def test_routing_group(device: Device, features: str, statements: str) -> None:
    file = parse_string(f"# routing for net n\n{features}")
    design = lift_design(file, device=device, name="top")
    text = write_design(design, device=device).text
    assert text == f'design top for "part-1"\n\n{statements}'


def test_fasm_without_net_comments_is_rejected(device: Device) -> None:
    with pytest.raises(FasmValidationError, match="names a net"):
        lift_design(parse_string("INT_X0Y0.B.A\n"), device=device, name="top")
