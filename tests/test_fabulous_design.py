"""A routed design on a real fabric, from FASM to FASM++ and back."""

import lzma
import re
from collections import Counter
from collections.abc import Iterable
from contextlib import suppress
from dataclasses import replace
from pathlib import Path
from string import ascii_uppercase

import pytest
from conftest import DATA_DIR
from typer.testing import CliRunner

from fasm_toolkit import (
    Address,
    Constant,
    Design,
    DesignError,
    Device,
    FasmFile,
    FasmLine,
    Instance,
    Net,
    SiteId,
    UnknownNameError,
    Version,
    anchors,
    compile_design,
    elaborate_design,
    footprint,
    lift_design,
    occupy,
    parse_design,
    parse_string,
    route_design,
    upgrade_design,
)
from fasm_toolkit.cli import app
from fasm_toolkit.design import (
    Hop,
    Inpin,
    Link,
    Macro,
    NetStatement,
    Outpin,
    Pin,
    Route,
    Setting,
)

_FABULOUS = DATA_DIR / "fabulous"


@pytest.fixture(scope="module")
def chipdb(tmp_path_factory: pytest.TempPathFactory) -> Path:
    path = tmp_path_factory.mktemp("fabulous") / "demo.bin"
    path.write_bytes(lzma.decompress((_FABULOUS / "demo.bin.xz").read_bytes()))
    return path


@pytest.fixture(scope="module")
def device(chipdb: Path) -> Device:
    return Device.open(chipdb)


@pytest.fixture(scope="module")
def routed() -> FasmFile:
    packed = (_FABULOUS / "counter.fasm.xz").read_bytes()
    return parse_string(lzma.decompress(packed).decode())


@pytest.fixture(scope="module")
def lifted(device: Device, routed: FasmFile) -> Design:
    return lift_design(routed, device=device, name="counter")


def _settings(lines: Iterable[FasmLine]) -> Counter[tuple[str, Address | None, int]]:
    return Counter(
        (line.feature.name, line.feature.address, line.feature.value)
        for line in lines
        if line.feature is not None
    )


def test_design_survives_the_round_trip(
    device: Device, routed: FasmFile, lifted: Design
) -> None:
    design = parse_design(lifted.to_string())
    assert design == lifted
    settings = _settings(compile_design(design, device=device))
    assert settings == _settings(routed)
    assert len(settings) == 765


def test_version_2_has_the_pips_of_version_1(
    device: Device, routed: FasmFile, lifted: Design
) -> None:
    first = lift_design(routed, device=device, name="counter", version=Version.V1)
    assert upgrade_design(first, device=device) == lifted
    pip, outpin = r"^PIP (\S+) ", r'^outpin "(.+)" '
    expected = {
        node: re.sub(pip, r"PIP \1/", re.sub(outpin, r"pin \1.", driver))
        for node, driver in occupy(first, device=device).drivers.items()
    }
    assert occupy(lifted, device=device).drivers == expected
    assert sum(driver.startswith("PIP ") for driver in expected.values()) == 432


def test_lifted_design_has_the_nets_and_sites_of_the_counter(lifted: Design) -> None:
    nets = [item for item in lifted.items if isinstance(item, Net)]
    sites = Counter(item.kind for item in lifted.items if isinstance(item, Instance))
    assert len(nets) == 43
    assert {f"'top_i.ctr[{bit}]'" for bit in range(16)} <= {net.name for net in nets}
    assert sites == {"FABULOUS_LC": 39, "IO_1_bidirectional_frame_config_pass": 28}


def test_logic_cells_have_typed_settings(lifted: Design) -> None:
    statements = [
        statement
        for item in lifted.items
        if isinstance(item, Instance) and item.kind == "FABULOUS_LC"
        for statement in item.statements
    ]
    assert all(isinstance(statement, Setting) for statement in statements)
    assert Counter(statement.name for statement in statements) == {"INIT": 39, "FF": 16}


def test_lut_equation_gives_the_init_of_a_logic_cell(device: Device) -> None:
    design = parse_design(
        """\
fasmpp 2
design and for "eFPGA"

inst and = FABULOUS_LC(X1Y1.A) {
  LUT.O = I0 & I3
}
"""
    )
    [init] = compile_design(design, device=device).features()
    assert (init.name, init.value) == ("X1Y1.A.INIT", 0xAA00)


@pytest.mark.parametrize(
    ("command", "tile", "wire"),
    [("downhill", "X1Y1", "LF_O"), ("uphill", "X1Y1", "JW2BEG7")],
)
def test_query_finds_a_pip_of_the_design(
    chipdb: Path, routed: FasmFile, command: str, tile: str, wire: str
) -> None:
    assert "X1Y1.LF_O.JW2BEG7" in {feature.name for feature in routed.features()}
    result = CliRunner().invoke(
        app, ["query", command, tile, wire, "--chipdb", str(chipdb)]
    )
    assert result.exit_code == 0, result.output
    assert "pip X1Y1/LF_O -> JW2BEG7" in result.output.splitlines()


def _pins(statement: NetStatement) -> list[Pin]:
    match statement.kind:
        case Outpin(pin) | Inpin(pin):
            return [pin]
        case Route(start, hops):
            steps = (start, *(hop.step for hop in hops))
            return [step for step in steps if isinstance(step, Pin)]
        case _:
            return []


def _opened(net: Net) -> Net:
    """Put one gap from the driver to each sink in the place of the routes."""
    pins = [pin for statement in net.statements for pin in _pins(statement)]
    constants = [
        statement.kind.start
        for statement in net.statements
        if isinstance(statement.kind, Route)
        and isinstance(statement.kind.start, Constant)
    ]
    driver, *sinks = dict.fromkeys([*constants, *pins])
    routes = [
        Route(start=driver, hops=(Hop(link=Link.GAP, step=sink),)) for sink in sinks
    ]
    return replace(net, statements=tuple(NetStatement(kind=route) for route in routes))


def _ends(design: Design) -> dict[str, set[Pin]]:
    return {
        item.name: {pin for statement in item.statements for pin in _pins(statement)}
        for item in design.items
        if isinstance(item, Net)
    }


def test_route_fills_every_net_of_the_counter(device: Device, lifted: Design) -> None:
    items = [_opened(item) if isinstance(item, Net) else item for item in lifted.items]
    opened = parse_design(replace(lifted, items=tuple(items)).to_string())
    routed = route_design(opened, device=device)
    assert opened.to_string().count(" ~> ") == 166
    assert " ~> " not in routed.to_string()
    assert _ends(routed) == _ends(lifted)
    others = [item for item in routed.items if not isinstance(item, Net)]
    assert others == [item for item in opened.items if not isinstance(item, Net)]
    compile_design(routed, device=device)


def test_route_leaves_a_routed_design_as_it_is(device: Device, lifted: Design) -> None:
    assert route_design(lifted, device=device) == lifted


def _macro_of(design: Design, tile: str) -> Macro:
    """Make a macro of the logic cells of a tile and the nets that stay between them."""
    cells = {
        item.name
        for item in design.items
        if isinstance(item, Instance) and item.name.startswith(f"{tile}.")
    }
    nets = [
        item
        for item in design.items
        if isinstance(item, Net)
        and cells.issuperset(
            pin.instance for statement in item.statements for pin in _pins(statement)
        )
    ]
    instances = [
        item
        for item in design.items
        if isinstance(item, Instance) and item.name in cells
    ]
    return Macro(name="cells", anchor=f"{tile}.A", items=(*instances, *nets))


@pytest.mark.parametrize("tile", ["X1Y8", "X1Y10", "X2Y8"])
def test_copy_has_the_features_of_its_macro(
    device: Device, lifted: Design, tile: str
) -> None:
    source = _macro_of(lifted, "X1Y8")
    assert Counter(type(item) for item in source.items) == {Instance: 8, Net: 4}
    parts = Design(header=lifted.header, items=source.items)
    copy = Instance(name="u", kind="cells", place=f"{tile}.A")
    copied = Design(header=lifted.header, items=(source, copy))
    expected = {
        (name.replace("X1Y8.", f"{tile}."), address, value): count
        for (name, address, value), count in _settings(
            compile_design(parts, device=device)
        ).items()
    }
    assert _settings(compile_design(copied, device=device)) == expected
    assert sum(expected.values()) == 31


def test_gap_in_a_macro_is_filled_for_every_copy(
    device: Device, lifted: Design
) -> None:
    source = _macro_of(lifted, "X1Y8")
    items = [_opened(item) if isinstance(item, Net) else item for item in source.items]
    tiles = ["X1Y8", "X1Y9", "X2Y8"]
    array = tuple(f"{tile}.A" for tile in tiles)
    copy = Instance(name="u", kind="cells", place=array)
    opened = Design(
        header=lifted.header, items=(replace(source, items=tuple(items)), copy)
    )
    routed = route_design(parse_design(opened.to_string()), device=device)
    assert " ~> " not in routed.to_string()
    lines = _settings(compile_design(routed, device=device))
    copies = [
        {
            (name.removeprefix(tile), address, value)
            for name, address, value in lines
            if name.startswith(f"{tile}.")
        }
        for tile in tiles
    ]
    assert copies[0] == copies[1] == copies[2]
    assert sum(len(copy) for copy in copies) == lines.total()


def _sites(device: Device) -> list[SiteId]:
    """Return every site of the fabric, whose tiles are called ``X1Y8``."""
    bels = [*ascii_uppercase, "TIEOFF", "CLK", "GND_DRV", "VCC_DRV"]
    sites = []
    for name in (f"X{x}Y{y}.{b}" for x in range(16) for y in range(16) for b in bels):
        with suppress(UnknownNameError):
            sites.append(device.site(name))
    assert len(sites) == 1129
    return sorted(sites)


def _fits(source: Macro, site: str, *, lifted: Design, device: Device) -> bool:
    copy = Instance(name="u", kind="cells", place=site)
    try:
        elaborate_design(
            Design(header=lifted.header, items=(source, copy)), device=device
        )
    except DesignError:
        return False
    return True


def test_anchors_are_the_sites_where_the_macro_elaborates(
    device: Device, lifted: Design
) -> None:
    source = _macro_of(lifted, "X1Y8")
    design = Design(header=lifted.header, items=(source,))
    sites = _sites(device)
    fits = [
        site
        for site in sites
        if _fits(source, device.site_name(site), lifted=lifted, device=device)
    ]
    found = anchors("cells", design, device=device)
    assert found == tuple(fits)
    assert len(found) == 84


@pytest.mark.parametrize("tile", ["X1Y8", "X1Y10", "X2Y8"])
def test_footprint_is_what_a_copy_occupies(
    device: Device, lifted: Design, tile: str
) -> None:
    source = _macro_of(lifted, "X1Y8")
    design = Design(header=lifted.header, items=(source,))
    copy = Instance(name="u", kind="cells", place=f"{tile}.A")
    copied = Design(header=lifted.header, items=(source, copy))
    used = occupy(copied, device=device)
    found = footprint("cells", design, anchor=device.site(f"{tile}.A"), device=device)
    assert sorted(found.sites) == sorted(used.sites)
    assert {f"PIP {device.pip_name(pip).path}" for pip in found.pips} == {
        driver.split(" of net ")[0]
        for driver in used.drivers.values()
        if driver.startswith("PIP ")
    }
