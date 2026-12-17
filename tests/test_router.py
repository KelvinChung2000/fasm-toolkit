"""Finding routes between pins."""

import os
from dataclasses import replace
from pathlib import Path

import pytest
from conftest import DATA_DIR
from typer.testing import CliRunner

from fasm_toolkit import (
    Design,
    DesignError,
    Device,
    Instance,
    Net,
    NodeId,
    Pin,
    Pip,
    PrjxrayDevice,
    UnroutableError,
    compile_design,
    find_routes,
    occupy,
    parse_design,
    parse_design_file,
)
from fasm_toolkit.cli import app

_DATABASE = os.environ.get("PRJXRAY_ARTIX7_DB")

_INSTANCES = 'inst "a" SLICEL at SLICE_X2Y0 {\n}\ninst "b" SLICEL at SLICE_X3Y0 {\n}\n'
_HEADER = 'fasmpp 1\ndesign "top" part "part-1"\n'
_BUFFER = 'inst "buffer" BUFHCE at BUFHCE_X1Y13 {\n}\n'
_NET = 'net "q" {\n  outpin "a" AQ\n  pip INT_X0Y0 A -> B\n}\n'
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


def test_clock_tiles_are_not_searched(database: Path) -> None:
    for path in [p for p in database.rglob("*") if p.is_file()]:
        text = f"\n{path.read_text(encoding='utf-8')}"
        text = text.replace('"INT"', '"CLK_INT"').replace("\nINT.", "\nCLK_INT.")
        path.unlink()
        name = path.name.replace("INT", "CLK_INT").replace("int", "clk_int")
        path.with_name(name).write_text(text[1:], encoding="utf-8")
    device = PrjxrayDevice.load(database, part="part-1")
    with pytest.raises(UnroutableError, match="outside the clock network"):
        _routes(device, design="", source="A", sink="C")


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
            ["--part", "part-1"],
            0,
            "# route 1, 1 PIP(s)\npip INT_X0Y0 A -> C  # hint\n",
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
        (["SLICE_X2Y0", "AQ", "SLICE_X3Y0", "AX"], [], 2, "give either"),
    ],
)
def test_cli_route(
    database: Path,
    tmp_path: Path,
    pins: list[str],
    options: list[str],
    exit_code: int,
    output: str,
) -> None:
    path = tmp_path / "top.fasmpp"
    path.write_text(f"{_HEADER}{_INSTANCES}{_NET}", encoding="utf-8")
    command = ["query", "route", *pins, "--database", str(database)]
    command += [str(path) if option == "FILE" else option for option in options]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == exit_code
    assert output in result.output


def _without_pips(design: Design, net: Net) -> Design:
    items = (replace(n, pips=()) if n is net else n for n in design.items)
    return replace(design, items=tuple(items))


@pytest.mark.skipif(_DATABASE is None, reason="PRJXRAY_ARTIX7_DB is not set")
def test_rerouted_blinky_needs_no_more_pips_than_nextpnr() -> None:
    assert _DATABASE is not None
    design = parse_design_file(DATA_DIR / "blinky.fasmpp")
    assert design.header is not None
    device = PrjxrayDevice.load(Path(_DATABASE), part=design.header.part)
    sites = {i.name: i.site for i in design.items if isinstance(i, Instance)}

    def node(pin: Pin) -> NodeId:
        return device.node(
            device.pin(site=device.site(sites[pin.instance]), name=pin.name)
        )

    nets = [
        net
        for net in design.items
        if isinstance(net, Net) and isinstance(net.source, Pin) and len(net.sinks) == 1
        if not any(pip.tile.startswith("CLK_") for pip in net.pips)
    ]
    assert len(nets) == 30
    for net in nets:
        assert isinstance(net.source, Pin)
        route = next(
            find_routes(
                source=node(net.source),
                sink=node(net.sinks[0]),
                occupancy=occupy(_without_pips(design, net), device=device),
                max_pips=len(net.pips),
            )
        )
        names = map(device.pip_name, route)
        pips = tuple(Pip(n.tile, n.source, n.destination) for n in names)
        items = (replace(n, pips=pips) if n is net else n for n in design.items)
        design = replace(design, items=tuple(items))
    compile_design(design, device=device)
