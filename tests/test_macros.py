"""What a macro tells to synthesis and to place and route, and the commands for it."""

from dataclasses import dataclass
from pathlib import Path

import pytest
from rich.text import Text
from typer.testing import CliRunner

from fasm_toolkit import (
    DesignError,
    Device,
    FasmValidationError,
    Footprint,
    Hdl,
    PinDirection,
    PipName,
    PortWire,
    anchors,
    footprint,
    stub,
)
from fasm_toolkit.cli import app


@dataclass(frozen=True, slots=True)
class _Case:
    """A macro ``m`` with the ports ``i`` and ``o``, and what it uses at ``site``."""

    chipdb: str
    text: str
    anchors: tuple[str, ...]
    site: str
    ports: tuple[tuple[str, str, str, PinDirection], ...]
    pips: tuple[PipName, ...]


_CASES = {
    "two_tile": _Case(
        chipdb="chipdb",
        text="""\
fasmpp 2
design d for "part-1"

macro m(at: Bel<PAD>) {
  pad = at {}
  i = loc(at)/MIX_I0
  o = loc(at)/MEET
  pad.Z -> loc(at)/TWIN0 -> o
}
""",
        anchors=("PAD_X0Y0",),
        site="PAD_X0Y0",
        ports=(
            ("i", "INT_X0Y0", "MIX_I0", PinDirection.INPUT),
            ("o", "INT_X0Y0", "MEET", PinDirection.OUTPUT),
        ),
        pips=(
            PipName("INT_X0Y0", "PAD_OUT", "TWIN0"),
            PipName("INT_X0Y0", "TWIN0", "MEET"),
        ),
    ),
    "source_first": _Case(
        chipdb="source_first_chipdb",
        text="""\
fasmpp 2
design d for "part-b"

macro m(at: Bel<LUT4>) {
  lut = at {}
  i = lut.I0
  o = lut.O
}
""",
        anchors=("X0Y0.A", "X1Y0.A"),
        site="X1Y0.A",
        ports=(
            ("i", "X1Y0", "I0", PinDirection.INPUT),
            ("o", "X1Y0", "O", PinDirection.OUTPUT),
        ),
        pips=(),
    ),
}

_VERILOG = """\
(* blackbox *)
module m (
  input i,
  output o
);
endmodule
"""

_VHDL = """\
library ieee;
use ieee.std_logic_1164.all;

entity m is
  port (
    i : in std_logic;
    o : out std_logic
  );
end entity;

architecture stub of m is
  attribute syn_black_box : boolean;
  attribute syn_black_box of stub : architecture is true;
begin
end architecture;
"""


@pytest.fixture(params=_CASES.values(), ids=_CASES.keys())
def case(request: pytest.FixtureRequest) -> _Case:
    return request.param


@pytest.fixture
def case_chipdb(case: _Case, request: pytest.FixtureRequest) -> Path:
    return request.getfixturevalue(case.chipdb)


@pytest.fixture
def case_device(case_chipdb: Path) -> Device:
    return Device.open(case_chipdb)


@pytest.fixture
def file(case: _Case, tmp_path: Path) -> Path:
    path = tmp_path / "m.fasmpp"
    path.write_text(case.text)
    return path


def test_anchors_are_site_ids(case: _Case, case_device: Device, file: Path) -> None:
    sites = anchors("m", file, device=case_device)
    assert sites == tuple(map(case_device.site, case.anchors))


def test_footprint_is_typed(case: _Case, case_device: Device, file: Path) -> None:
    bel = case_device.site(case.site)
    found = footprint("m", file, bel=bel, device=case_device)
    ports = tuple(
        PortWire(
            name=name,
            wire=case_device.wire(tile=case_device.tile(tile), name=wire),
            direction=direction,
        )
        for name, tile, wire, direction in case.ports
    )
    assert found == Footprint(sites=(bel,), pips=found.pips, ports=ports)
    assert tuple(map(case_device.pip_name, found.pips)) == case.pips


@pytest.mark.parametrize(
    ("hdl", "option", "text"),
    [(Hdl.VERILOG, "--verilog", _VERILOG), (Hdl.VHDL, "--vhdl", _VHDL)],
)
def test_stub_has_the_ports(
    case_chipdb: Path, file: Path, hdl: Hdl, option: str, text: str
) -> None:
    assert stub(file, ["m"], device=Device.open(case_chipdb), hdl=hdl) == text
    command = ["stub", str(file), "--macro", "m", "--chipdb", str(case_chipdb), option]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (0, text)


@pytest.mark.parametrize(
    ("options", "message"),
    [
        (["--macro", "m"], "give one of --verilog and --vhdl"),
        (["--macro", "m", "--verilog", "--vhdl"], "give one of --verilog and --vhdl"),
        (["--verilog"], "Missing option '--macro'"),
    ],
)
def test_cli_stub_needs_a_macro_and_one_language(
    chipdb: Path, tmp_path: Path, options: list[str], message: str
) -> None:
    file = tmp_path / "m.fasmpp"
    file.write_text(_CASES["two_tile"].text)
    command = ["stub", str(file), "--chipdb", str(chipdb), *options]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (2, "")
    assert message in Text.from_ansi(result.stderr).plain


def test_cli_query_anchors(case: _Case, case_chipdb: Path, file: Path) -> None:
    command = ["query", "anchors", "m", str(file), "--chipdb", str(case_chipdb)]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout.split()) == (0, [*case.anchors])


@pytest.mark.parametrize(
    ("macro", "message"),
    [
        ("n", "no name is called `n`. Define it above this line"),
        ("m<4>", "macro `m` takes 0 arguments in `< >`, but this one has 1"),
    ],
)
def test_faults_are_design_errors(
    case: _Case,
    case_chipdb: Path,
    case_device: Device,
    file: Path,
    macro: str,
    message: str,
) -> None:
    bel = case_device.site(case.site)
    for call in (
        lambda: anchors(macro, file, device=case_device),
        lambda: footprint(macro, file, bel=bel, device=case_device),
        lambda: stub(file, [macro], device=case_device, hdl=Hdl.VERILOG),
    ):
        with pytest.raises(DesignError) as caught:
            call()
        assert str(caught.value) == message
    command = ["query", "anchors", macro, str(file), "--chipdb", str(case_chipdb)]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stderr) == (1, f"{file}: {message}\n")


def test_macros_are_in_version_2_only(device: Device, tmp_path: Path) -> None:
    file = tmp_path / "m.fasm"
    file.write_text("INT_X0Y0.LUT.INIT[0]\n")
    with pytest.raises(
        FasmValidationError, match="only FASM\\+\\+ version 2 has macros"
    ):
        anchors("m", file, device=device)
