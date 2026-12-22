"""What a macro tells to synthesis and to place and route, and the commands for it."""

from dataclasses import dataclass
from pathlib import Path

import pytest
from rich.text import Text
from typer.testing import CliRunner

from fasm_toolkit import (
    Design,
    DesignError,
    Device,
    Footprint,
    Hdl,
    PinDirection,
    PipName,
    PortWire,
    anchors,
    footprint,
    parse_design,
    stub,
)
from fasm_toolkit.cli import app


@dataclass(frozen=True, slots=True)
class _Case:
    """A macro ``m`` with the ports ``in`` and ``out``, and what it uses at ``site``."""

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
design "d" part "part-1"

macro "m" anchor "pad" {
  inst "pad" PAD at PAD_X0Y0 {
  }
  net "i" port "in" at INT_X0Y0 MIX_I0 {
  }
  net "o" port "out" at INT_X0Y0 MEET {
    route "pad" Z -> INT_X0Y0 TWIN0 -> MEET
  }
}
""",
        anchors=("PAD_X0Y0",),
        site="PAD_X0Y0",
        ports=(
            ("in", "INT_X0Y0", "MIX_I0", PinDirection.INPUT),
            ("out", "INT_X0Y0", "MEET", PinDirection.OUTPUT),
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
design "d" part "part-b"

macro "m" anchor "lut" {
  inst "lut" LUT4 at X0Y0.A {
  }
  net "i" port "in" at "lut" I0 {
  }
  net "o" port "out" at "lut" O {
  }
}
""",
        anchors=("X0Y0.A", "X1Y0.A"),
        site="X1Y0.A",
        ports=(
            ("in", "X1Y0", "I0", PinDirection.INPUT),
            ("out", "X1Y0", "O", PinDirection.OUTPUT),
        ),
        pips=(),
    ),
}

_VERILOG = """\
(* blackbox *)
module m (
  input in,
  output out
);
endmodule
"""

_VHDL = """\
library ieee;
use ieee.std_logic_1164.all;

entity m is
  port (
    \\in\\ : in std_logic;
    \\out\\ : out std_logic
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
def design(case: _Case) -> Design:
    return parse_design(case.text)


def test_anchors_are_site_ids(case: _Case, case_device: Device, design: Design) -> None:
    sites = anchors("m", design, device=case_device)
    assert sites == tuple(map(case_device.site, case.anchors))


def test_footprint_is_typed(case: _Case, case_device: Device, design: Design) -> None:
    anchor = case_device.site(case.site)
    found = footprint("m", design, anchor=anchor, device=case_device)
    ports = tuple(
        PortWire(
            name=name,
            wire=case_device.wire(tile=case_device.tile(tile), name=wire),
            direction=direction,
        )
        for name, tile, wire, direction in case.ports
    )
    assert found == Footprint(sites=(anchor,), pips=found.pips, ports=ports)
    assert tuple(map(case_device.pip_name, found.pips)) == case.pips


@pytest.mark.parametrize(
    ("hdl", "option", "text"),
    [(Hdl.VERILOG, "--verilog", _VERILOG), (Hdl.VHDL, "--vhdl", _VHDL)],
)
def test_stub_has_the_ports(
    case: _Case,
    case_chipdb: Path,
    design: Design,
    tmp_path: Path,
    hdl: Hdl,
    option: str,
    text: str,
) -> None:
    assert stub(design, device=Device.open(case_chipdb), hdl=hdl) == text
    file = tmp_path / "m.fasmpp"
    file.write_text(case.text)
    command = ["stub", str(file), "--chipdb", str(case_chipdb), option]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (0, text)


@pytest.mark.parametrize("options", [[], ["--verilog", "--vhdl"]])
def test_cli_stub_needs_one_language(
    chipdb: Path, tmp_path: Path, options: list[str]
) -> None:
    file = tmp_path / "m.fasmpp"
    file.write_text(_CASES["two_tile"].text)
    command = ["stub", str(file), "--chipdb", str(chipdb), *options]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (2, "")
    error = Text.from_ansi(result.stderr).plain
    assert "give one of --verilog and --vhdl" in error


def test_cli_query_anchors(case: _Case, case_chipdb: Path, tmp_path: Path) -> None:
    file = tmp_path / "m.fasmpp"
    file.write_text(case.text)
    command = ["query", "anchors", "m", str(file), "--chipdb", str(case_chipdb)]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout.split()) == (0, [*case.anchors])


def test_faults_are_design_errors(
    case: _Case, case_chipdb: Path, case_device: Device, design: Design, tmp_path: Path
) -> None:
    fault = "no macro is called 'n'. The macros are m"
    with pytest.raises(DesignError) as caught:
        anchors("n", design, device=case_device)
    assert str(caught.value) == fault
    anchor = case_device.site(case.site)
    with pytest.raises(DesignError) as caught:
        footprint("n", design, anchor=anchor, device=case_device)
    assert str(caught.value) == fault
    with pytest.raises(DesignError, match="the design has no macros"):
        stub(
            Design(header=design.header, items=()), device=case_device, hdl=Hdl.VERILOG
        )

    file = tmp_path / "m.fasmpp"
    file.write_text(case.text)
    command = ["query", "anchors", "n", str(file), "--chipdb", str(case_chipdb)]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stderr) == (1, f"{file}: {fault}\n")
