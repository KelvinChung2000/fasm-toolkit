"""Finding routes between pins."""

from pathlib import Path

import pytest
from conftest import load_text
from typer.testing import CliRunner

from fasm_toolkit import (
    DesignError,
    Device,
    NodeId,
    Occupancy,
    UnroutableError,
    find_routes,
    occupy,
)
from fasm_toolkit.cli import app

_NET = "a = SLICE_X2Y0 {}\nb = SLICE_X3Y0 {}\nq = a.AQ -> INT_X0Y0/B\n"
_BUFFER = "buffer = BUFHCE_X1Y13 {}\n"
_THROUGH_BUFFER = [
    "INT_X0Y0/LUT_OUT -> CLK_IN",
    "INT_X0Y0/CLK_IN -> CLK_OUT",
    "INT_X0Y0/CLK_OUT -> SPINE",
]


def _node(device: Device, wire: str) -> NodeId:
    return device.node(device.wire(tile=device.tile("INT_X0Y0"), name=wire))


def _occupancy(statements: str, *, folder: Path, device: Device) -> Occupancy:
    text = f'design top for "part-1"\n{statements}'
    return occupy(load_text(text, folder=folder, device=device), device=device)


def _routes(
    occupancy: Occupancy, *, source: str, sink: str, max_pips: int = 10
) -> list[list[str]]:
    device = occupancy.device
    routes = find_routes(
        source=_node(device, source),
        sink=_node(device, sink),
        occupancy=occupancy,
        max_pips=max_pips,
    )
    return sorted([str(device.pip_name(pip)) for pip in route] for route in routes)


@pytest.mark.parametrize(
    ("design", "source", "sink", "routes"),
    [
        ("", "A", "C", [["INT_X0Y0/A -> C"]]),
        ("", "LUT_OUT", "SPINE", [_THROUGH_BUFFER]),
        (_NET, "A", "C", [["INT_X0Y0/A -> C"], ["INT_X0Y0/B -> C"]]),
    ],
    ids=["one PIP", "through a site", "from anywhere on the net"],
)
def test_routes_with_the_fewest_pips(
    device: Device,
    tmp_path: Path,
    design: str,
    source: str,
    sink: str,
    routes: list[list[str]],
) -> None:
    occupancy = _occupancy(design, folder=tmp_path, device=device)
    assert _routes(occupancy, source=source, sink=sink) == routes


@pytest.mark.parametrize(
    ("design", "source", "sink", "max_pips", "fault"),
    [
        ("", "LUT_OUT", "SPINE", 2, "has 2 PIPs or fewer"),
        ("", "SPINE", "A", 10, "no route"),
        (_BUFFER, "LUT_OUT", "SPINE", 10, "no route"),
        (_NET, "A", "B", 10, "already reaches"),
        ("INT_X0Y0.B.GND\n", "A", "B", 10, "INT_X0Y0.B.GND already drives"),
    ],
    ids=["too long", "no way", "occupied site", "already reached", "driven sink"],
)
def test_unroutable_sink_is_rejected(
    device: Device,
    tmp_path: Path,
    design: str,
    source: str,
    sink: str,
    max_pips: int,
    fault: str,
) -> None:
    occupancy = _occupancy(design, folder=tmp_path, device=device)
    with pytest.raises(UnroutableError, match=fault):
        _routes(occupancy, source=source, sink=sink, max_pips=max_pips)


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


def test_device_search_needs_no_design(device: Device) -> None:
    source, sink = _node(device, "LUT_OUT"), _node(device, "SPINE")
    routes = device.find_routes(source=source, sink=sink, max_pips=10)
    names = [[str(device.pip_name(pip)) for pip in route] for route in routes]
    assert names == [_THROUGH_BUFFER]
    with pytest.raises(UnroutableError, match="has 2 PIPs or fewer"):
        device.find_routes(source=source, sink=sink, max_pips=2)


def test_design_with_a_wrong_name_is_not_searched(
    device: Device, source_first: Device, tmp_path: Path
) -> None:
    design = load_text("X0Y0.Q.OUT\n", folder=tmp_path, device=source_first)
    with pytest.raises(DesignError, match="no tile 'X0Y0'"):
        occupy(design, device=device)


@pytest.mark.parametrize(
    ("pins", "options", "exit_code", "output"),
    [
        (
            ["SLICE_X2Y0", "AQ", "SLICE_X3Y0", "AX"],
            [],
            0,
            "# route 1, 1 PIP(s)\nINT_X0Y0/A -> C  # hint\n",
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
def test_cli_route(
    chipdb: Path,
    tmp_path: Path,
    pins: list[str],
    options: list[str],
    exit_code: int,
    output: str,
) -> None:
    path = tmp_path / "top.fasmpp"
    path.write_text(f'design top for "part-1"\n{_NET}', encoding="utf-8")
    command = ["query", "route", *pins, "--chipdb", str(chipdb)]
    command += [str(path) if option == "FILE" else option for option in options]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == exit_code
    assert output in result.output
