"""Finding routes between pins."""

from pathlib import Path

import pytest
from typer.testing import CliRunner

from fasm_toolkit import (
    DesignError,
    Device,
    NodeId,
    Occupancy,
    UnroutableError,
    find_routes,
    occupy,
    parse_design,
)
from fasm_toolkit.cli import app

_INSTANCES = 'inst "a" SLICEL at SLICE_X2Y0 {\n}\ninst "b" SLICEL at SLICE_X3Y0 {\n}\n'
_HEADER = 'fasmpp 1\ndesign "top" part "part-1"\n'
_BUFFER = 'inst "buffer" BUFHCE at BUFHCE_X1Y13 {\n}\n'
_NET = 'net "q" {\n  outpin "a" AQ\n  pip INT_X0Y0 A -> B\n}\n'
_VERSION_1 = f"{_HEADER}{_INSTANCES}{_NET}"
_VERSION_2 = """\
fasmpp 2
design top for "part-1"
inst a = SLICEL(SLICE_X2Y0)
inst b = SLICEL(SLICE_X3Y0)
net q {
  outpin a.AQ
  pip INT_X0Y0/A -> B
}
"""
_THROUGH_BUFFER = [
    "INT_X0Y0 LUT_OUT -> CLK_IN",
    "INT_X0Y0 CLK_IN -> CLK_OUT",
    "INT_X0Y0 CLK_OUT -> SPINE",
]


def _node(device: Device, wire: str) -> NodeId:
    return device.node(device.wire(tile=device.tile("INT_X0Y0"), name=wire))


def _routes(
    device: Device, *, design: str, source: str, sink: str, max_pips: int = 10
) -> list[list[str]]:
    routes = find_routes(
        source=_node(device, source),
        sink=_node(device, sink),
        occupancy=occupy(parse_design(design), device=device),
        max_pips=max_pips,
    )
    return sorted([str(device.pip_name(pip)) for pip in route] for route in routes)


@pytest.mark.parametrize(
    ("design", "source", "sink", "routes"),
    [
        ("", "A", "C", [["INT_X0Y0 A -> C"]]),
        ("", "LUT_OUT", "SPINE", [_THROUGH_BUFFER]),
        (f"{_INSTANCES}{_NET}", "A", "C", [["INT_X0Y0 A -> C"], ["INT_X0Y0 B -> C"]]),
    ],
    ids=["one PIP", "through a site", "from anywhere on the net"],
)
def test_routes_with_the_fewest_pips(
    device: Device, design: str, source: str, sink: str, routes: list[list[str]]
) -> None:
    assert _routes(device, design=design, source=source, sink=sink) == routes


@pytest.mark.parametrize(
    ("design", "source", "sink", "max_pips", "fault"),
    [
        ("", "LUT_OUT", "SPINE", 2, "has 2 PIPs or fewer"),
        ("", "SPINE", "A", 10, "no route"),
        (_BUFFER, "LUT_OUT", "SPINE", 10, "no route"),
        (f"{_INSTANCES}{_NET}", "A", "B", 10, "already reaches"),
        ("INT_X0Y0.B.GND\n", "A", "B", 10, "INT_X0Y0.B.GND already drives"),
    ],
    ids=["too long", "no way", "occupied site", "already reached", "driven sink"],
)
def test_unroutable_sink_is_rejected(
    device: Device, design: str, source: str, sink: str, max_pips: int, fault: str
) -> None:
    with pytest.raises(UnroutableError, match=fault):
        _routes(device, design=design, source=source, sink=sink, max_pips=max_pips)


def test_pip_that_needs_other_tiles_is_not_searched(source_first: Device) -> None:
    tile = source_first.tile("X0Y0")
    source, sink = (
        source_first.wire(tile=tile, name=name) for name in ("SPINE", "CLK")
    )
    assert source_first.needs_other_tiles(
        source_first.pip(source=source, destination=sink)
    )
    with pytest.raises(UnroutableError, match="need features in other tiles"):
        find_routes(
            source=source_first.node(source),
            sink=source_first.node(sink),
            occupancy=Occupancy(source_first),
            max_pips=10,
        )


def test_design_with_a_wrong_name_is_not_searched(device: Device) -> None:
    with pytest.raises(DesignError, match="no wire 'TYPO'"):
        occupy(
            parse_design('net "n" gnd {\n  pip INT_X0Y0 A -> TYPO\n}\n'), device=device
        )


@pytest.mark.parametrize(
    ("pins", "options", "exit_code", "output"),
    [
        (
            ["SLICE_X2Y0", "AQ", "SLICE_X3Y0", "AX"],
            [],
            0,
            "# route 1, 1 PIP(s)\npip INT_X0Y0/A -> C  # hint\n",
        ),
        (
            ["SLICE_X2Y0", "AQ", "SLICE_X3Y0", "AX"],
            ["--design", "FILE", "--count", "2"],
            0,
            "# route 2, 1 PIP(s)\n",
        ),
        (
            ["SLICE_X3Y0", "AX", "SLICE_X3Y0", "AX"],
            ["--design", "FILE"],
            1,
            "not an output",
        ),
        (
            ["SLICE_X2Y0", "AQ", "SLICE_X3Y0", "A"],
            ["--design", "FILE"],
            1,
            "not an input",
        ),
    ],
)
@pytest.mark.parametrize("text", [_VERSION_1, _VERSION_2], ids=["1", "2"])
def test_cli_route(
    chipdb: Path,
    tmp_path: Path,
    pins: list[str],
    options: list[str],
    exit_code: int,
    output: str,
    text: str,
) -> None:
    path = tmp_path / "top.fasmpp"
    path.write_text(text, encoding="utf-8")
    command = ["query", "route", *pins, "--chipdb", str(chipdb)]
    command += [str(path) if option == "FILE" else option for option in options]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == exit_code
    assert output in result.output
