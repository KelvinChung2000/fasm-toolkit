"""FASM++ parsing and compilation."""

import json
from pathlib import Path

import pytest
from conftest import EXAMPLES, example, load_text
from typer.testing import CliRunner

from fasm_toolkit import (
    Annotation,
    Constant,
    Design,
    DesignError,
    Device,
    FasmLoadError,
    FasmSyntaxError,
    FasmValidationError,
    Header,
    Instance,
    Net,
    Pin,
    PipName,
    ValueFormat,
    Version,
    Via,
    compile_design,
    load_design,
    occupy,
    parse_design,
    parse_string,
    route_design,
    write_design,
)
from fasm_toolkit.cli import app
from fasm_toolkit.design import (
    And,
    Call,
    Expression,
    Hop,
    Inpin,
    Input,
    Item,
    Link,
    Lut,
    NetStatement,
    Not,
    Number,
    Or,
    Outpin,
    Prohibit,
    Region,
    Route,
    Setting,
    Through,
    WireName,
    WireStep,
    Xor,
)

_DESIGN = """\
fasmpp 1
design "demo" part "part-1"
INT_X0Y0.LUT.INIT[0]
inst "ff" SLICEL at SLICE_X2Y0 {
  AFF.ZINI
}
inst "lut" SLICEL at SLICE_X3Y0 {  # drives the clock
  ALUT.INIT[1:0] = 2'b10
}
net "q" {
  outpin "ff" AQ
  inpin "lut" AX
  pip INT_X0Y0 A -> B
  pip INT_X0Y0 B -> C  # no bits
}
net "clk" {
  outpin "lut" A
  pip INT_X0Y0 LUT_OUT -> CLK_IN
  pip INT_X0Y0 CLK_IN -> CLK_OUT
}
"""

_FASM = """\
INT_X0Y0.LUT.INIT[0]
INT_X0Y0.SLICEL_X0.AFF.ZINI
INT_X0Y0.SLICEL_X1.ALUT.INIT[1:0] = 2'b10
# net q
INT_X0Y0.B.A
INT_X0Y0.C.B
# net clk
INT_X0Y0.CLK_IN.LUT_OUT
INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE
INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE
"""


@pytest.mark.parametrize("name", EXAMPLES)
def test_fasm_is_fasmpp(name: str) -> None:
    text = example(name).read_text(encoding="utf-8")
    assert parse_design(text) == Design(header=None, items=parse_string(text).lines)


@pytest.mark.parametrize("word", ["net", "inst", "design", "fasmpp", "pip", "gnd"])
@pytest.mark.parametrize("suffix", ["", " = 1", ".A", "[3]"])
def test_keywords_stay_usable_as_feature_names(word: str, suffix: str) -> None:
    text = f"{word}{suffix}\n"
    assert parse_design(text).items == parse_string(text).lines


def test_statements_become_typed_items() -> None:
    design = parse_design(
        'fasmpp 1\ndesign "top" part "p"\n'
        'inst "a\\"b" SLICEL at SLICE_X0Y0 {\n  AFF.ZINI\n}\n'
        'net "zero" gnd {\n  inpin "a\\"b" A1\n  pip T X -> Y\n}\n'
    )
    assert design == Design(
        header=Header(version=Version.V1, name="top", part="p"),
        items=(
            Instance(
                name='a"b',
                kind="SLICEL",
                place="SLICE_X0Y0",
                statements=parse_string("AFF.ZINI").lines,
                line=3,
            ),
            Net(
                name="zero",
                constant=Constant.GND,
                statements=(
                    NetStatement(Inpin(Pin(instance='a"b', name="A1")), line=7),
                    NetStatement(
                        PipName(tile="T", source="X", destination="Y"), line=8
                    ),
                ),
                line=6,
            ),
        ),
    )


_VERSION_2 = """\
fasmpp 2
design top for "part-1"

INT_X0Y0.LUT.INIT[0]

mix = MIX_X0Y0 {
  TABLE = 8'h2D { cell = "u\\"ff" }
  CLOCK = RISING
  INIT[1:0] = 1
}
pad = PAD_X0Y0 {
  SPEED = FAST
}
lut = SLICE_X3Y0 {
  ALUT.O6 = A1 & ~A2 | A1 ^ (A2 | 1'b0)
}

prohibit(BUFHCE_X1Y13)
prohibit(INT_X0Y0/LUT_IN2)
prohibit(INT_X0Y0/B -> C)
prohibit(region(HALF_X0Y1, HALF_X0Y1))

n = [pad.Z -> MIX_X0Y0.I -> MIX_X0Y0.O, INT_X0Y0/TWIN0 -> TWIN1 -> pad.D]
zero = 1'b0 ~> INT_X0Y0/B
"""


def _version_2_items() -> tuple[Item, ...]:
    """The items of ``_VERSION_2``."""
    pad = Pin(instance="pad", name="Z")
    a1, a2 = Input("A1"), Input("A2")
    function = Or(And(a1, Not(a2)), Xor(a1, Or(a2, right=False)))
    mix = Instance(
        name="mix",
        kind="MIX",
        place="MIX_X0Y0",
        statements=(
            Setting(
                "TABLE",
                Number(0x2D, ValueFormat.VERILOG_HEX, width=8),
                annotations=(Annotation("cell", 'u\\"ff'),),
            ),
            Setting("CLOCK", "RISING"),
            *parse_string("INIT[1:0] = 1").lines,
        ),
    )
    lut = Instance(
        name="lut",
        kind="SLICEL",
        place="SLICE_X3Y0",
        statements=(Lut("ALUT", "O6", function),),
    )
    through = Route(
        start=pad,
        hops=(Hop(Through(site="MIX_X0Y0", entry="I", exit="O")),),
    )
    branch = Route(
        start=WireName("INT_X0Y0", "TWIN0"),
        hops=(
            Hop(WireStep(None, "TWIN1")),
            Hop(Pin("pad", "D")),
        ),
    )
    gap = Route(
        start=Constant.GND, hops=(Hop(WireStep("INT_X0Y0", "B"), link=Link.GAP),)
    )
    return (
        *parse_string("INT_X0Y0.LUT.INIT[0]").lines,
        mix,
        Instance("pad", "PAD", "PAD_X0Y0", statements=(Setting("SPEED", "FAST"),)),
        lut,
        Prohibit("BUFHCE_X1Y13"),
        Prohibit(WireName("INT_X0Y0", "LUT_IN2")),
        Prohibit(PipName("INT_X0Y0", source="B", destination="C")),
        Prohibit(Region("HALF_X0Y1", "HALF_X0Y1")),
        Net("n", None, statements=(NetStatement(through), NetStatement(branch))),
        Net("zero", None, statements=(NetStatement(gap),)),
    )


def test_version_2_statements_become_typed_items(
    device: Device, tmp_path: Path
) -> None:
    built = Design(Header(Version.V2, "top", "part-1"), items=_version_2_items())
    design = load_text(_VERSION_2, folder=tmp_path, device=device)
    assert design == built
    for each in (design, built):
        written = write_design(each, device=device)
        assert (written.text, written.renamed) == (_VERSION_2, ())


def test_version_2_statements_keep_their_lines(device: Device, tmp_path: Path) -> None:
    design = load_text(_VERSION_2, folder=tmp_path, device=device)
    mix, pad, lut = (item for item in design.items if isinstance(item, Instance))
    data, zero = (item for item in design.items if isinstance(item, Net))
    prohibits = [item.line for item in design.items if isinstance(item, Prohibit)]
    assert [item.line for item in (mix, pad, lut)] == [6, 11, 14]
    settings = [s.line for s in mix.statements if isinstance(s, Setting)]
    assert settings == [7, 8]
    assert (data.line, [s.line for s in data.statements]) == (23, [23, 23])
    assert (zero.line, prohibits) == (24, [18, 19, 20, 21])


def test_version_2_without_a_device_is_a_fault(device: Device) -> None:
    fault = r"needs a device. Read the file with `load_design\(path, device\)`"
    with pytest.raises(FasmValidationError, match=fault):
        parse_design(_VERSION_2)
    design = Design(Header(Version.V2, "top", "part-1"), items=())
    with pytest.raises(FasmValidationError, match="Write it with `write_design"):
        design.to_string()
    assert write_design(design, device=device).text == (
        'fasmpp 2\ndesign top for "part-1"\n'
    )


def test_version_1_cannot_write_a_part_of_version_2(device: Device) -> None:
    pad = Instance("pad", "PAD", "PAD_X0Y0", statements=(Setting("LEVEL", "LOW"),))
    design = Design(Header(Version.V1, "top", "part-1"), items=(pad,))
    fault = "^`SETTING = VALUE` needs FASM"
    with pytest.raises(FasmValidationError, match=fault):
        design.to_string()
    with pytest.raises(DesignError, match=fault):
        write_design(design, device=device)


@pytest.mark.parametrize("text", [_DESIGN, "a.b[0]\n"], ids=["version 1", "FASM"])
def test_every_kind_of_file_loads_and_is_written(
    device: Device, tmp_path: Path, text: str
) -> None:
    design = load_text(text, folder=tmp_path, device=device)
    assert design == parse_design(text)
    written = write_design(design, device=device)
    assert (written.text, written.renamed) == (design.to_string(), ())


def test_name_that_the_language_cannot_have_changes(
    device: Device, tmp_path: Path
) -> None:
    pads = (Instance("a/b.c", "PAD", "PAD_X0Y0"), Instance("a/b", "MIX", "MIX_X0Y0"))
    design = Design(Header(Version.V2, "top", "part-1"), items=pads)
    written = write_design(design, device=device)
    assert written.renamed == ()
    loaded = load_text(written.text, folder=tmp_path, device=device)
    assert loaded == design


@pytest.mark.parametrize(
    ("item", "message"),
    [
        (Prohibit(3), "is not a str, WireName, PipName or Region"),
        (
            Net(
                "n",
                None,
                statements=(
                    NetStatement(
                        Route(Constant.GND, hops=(Hop(WireStep("T", "A"), "~>"),))
                    ),
                ),
            ),
            "is not a Link",
        ),
        (Instance("i", "S", place=3), "not an instance of 'str'"),
        (Setting("A", 1), "is not a str or a Number"),
        (Lut("A", "O", "A1"), "is not an expression"),
    ],
)
def test_item_that_no_text_gives_is_not_written(
    device: Device, item: Item | Setting | Lut, message: str
) -> None:
    if isinstance(item, Setting | Lut):
        item = Instance("i", "MIX", "MIX_X0Y0", statements=(item,))
    design = Design(Header(Version.V2, "top", "part-1"), items=(item,))
    with pytest.raises(TypeError, match=message):
        write_design(design, device=device)


def _write_files(folder: Path, files: dict[str, str]) -> Path:
    """Write version 2 files with these statements. Return the path of the first."""
    for name, statements in files.items():
        path = folder / name
        path.write_text(f'fasmpp 2\ndesign top for "part-1"\n{statements}')
    return folder / next(iter(files))


@pytest.mark.parametrize(
    ("files", "error", "code", "parts"),
    [
        pytest.param(
            {"a.fasmpp": 'import "b.fasmpp" as b\n'},
            FasmLoadError,
            "load",
            ["b.fasmpp: the file cannot be read", "a.fasmpp imports it on line 3"],
            id="missing",
        ),
        pytest.param(
            {
                "a.fasmpp": 'import "b.fasmpp" as b\n',
                "b.fasmpp": 'import "a.fasmpp" as a\n',
            },
            FasmLoadError,
            "load",
            ["b.fasmpp -> ", "a.fasmpp: the file imports itself"],
            id="cycle",
        ),
        pytest.param(
            {"a.fasmpp": 'import "b.fasmpp" as b\n', "b.fasmpp": "a = = 5\n"},
            FasmSyntaxError,
            "syntax",
            ["b.fasmpp: unexpected '='", "a.fasmpp imports it on line 3"],
            id="syntax",
        ),
        pytest.param(
            {"a.fasmpp": "a = = 5\n"},
            FasmSyntaxError,
            "syntax",
            ["unexpected '=' at line 3"],
            id="syntax-of-the-main-file",
        ),
    ],
)
def test_faulty_file_is_named(
    device: Device,
    chipdb: Path,
    tmp_path: Path,
    files: dict[str, str],
    error: type[FasmLoadError | FasmSyntaxError],
    code: str,
    parts: list[str],
) -> None:
    main = _write_files(tmp_path, files)
    with pytest.raises(error) as caught:
        load_design(main, device=device)
    for part in parts:
        assert part in str(caught.value)
    command = ["compile", str(main), "--chipdb", str(chipdb), "--json"]
    result = CliRunner().invoke(app, command)
    (fault,) = json.loads(result.stderr)
    assert (fault["message"], fault["code"]) == (str(caught.value), code)


def _write_library(folder: Path, entry: str) -> Path:
    """Write a design that calls a macro of another file. Return its path."""
    source = (
        f"macro m(at: Bel<PAD>) {{\n  i = at {{\n    {entry}\n  }}\n  z = i.Z\n}}\n"
    )
    statements = (
        'import "lib.fasmpp" as lib\n'
        "u = lib.m(PAD_X0Y0)\n"
        "n = u.z -> INT_X0Y0/TWIN0 -> MEET\n"
    )
    return _write_files(folder, {"top.fasmpp": statements, "lib.fasmpp": source})


_FLAT = """\
fasmpp 2
design top for "part-1"

u.i = PAD_X0Y0 {
  SPEED = FAST
}

n = u.i.Z -> INT_X0Y0/TWIN0 -> MEET
"""


def test_elaborate_writes_the_flat_design(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    main = _write_library(tmp_path, "SPEED = FAST")
    design = load_design(main, device=device)
    assert write_design(design, device=device).text == _FLAT
    command = ["elaborate", str(main), "--chipdb", str(chipdb)]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (0, _FLAT)
    flat = load_text(_FLAT, folder=tmp_path, device=device)
    assert flat == design
    compiled = [compile_design(each, device=device).lines for each in (design, flat)]
    assert compiled[0] == compiled[1]


def test_calls_of_a_design_are_typed(device: Device, tmp_path: Path) -> None:
    main = _write_library(tmp_path, "SPEED = FAST")
    design = load_design(main, device=device)
    cell, net = design.items
    assert isinstance(cell, Instance)
    assert isinstance(net, Net)
    assert design.files == (main, tmp_path / "lib.fasmpp")
    assert design.calls == (Call(text="u = m(...)", line=4),)
    assert (cell.file, cell.line, cell.call) == (1, 4, 0)
    assert (net.file, net.line, net.call) == (0, 5, None)


_OPEN = """\
fasmpp 2
design d for "part-1"

i = PAD_X0Y0 {}
o = MIX_X0Y0 {}

n = i.Z ~> INT_X0Y0/MEET
m = o.O ~> INT_X0Y0/B
"""

_FILLED = _OPEN.replace("i.Z ~> INT_X0Y0/MEET", "i.Z -> INT_X0Y0/TWIN0 -> MEET")
_NO_PATH = (
    "no path leads from o.O to INT_X0Y0/B. PIPs that need features in other tiles "
    "are not searched. Write the steps, or choose another end"
)


def test_route_fills_the_gaps_of_the_named_nets(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    main = tmp_path / "open.fasmpp"
    main.write_text(_OPEN)
    design = load_design(main, device=device)
    routed = route_design(design, device=device, nets=["n*"])
    assert write_design(routed, device=device).text == _FILLED
    command = ["route", str(main), "--chipdb", str(chipdb), "--net", "n"]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (0, _FILLED)


@pytest.mark.parametrize(
    ("nets", "line", "code", "message"),
    [
        pytest.param([], 8, "no-path", _NO_PATH, id="no-path"),
        pytest.param(
            ["x*"],
            None,
            "unknown-net",
            "no net is called `x*`. Correct the name, or put `*` for any text",
            id="unknown-net",
        ),
    ],
)
def test_route_names_what_it_cannot_fill(
    device: Device,
    chipdb: Path,
    tmp_path: Path,
    nets: list[str],
    line: int | None,
    code: str,
    message: str,
) -> None:
    main = tmp_path / "open.fasmpp"
    main.write_text(_OPEN)
    with pytest.raises(DesignError) as caught:
        route_design(load_design(main, device=device), device=device, nets=nets)
    (fault,) = caught.value.diagnostics
    assert (fault.message, fault.code, fault.line) == (message, code, line)
    options = [option for net in nets for option in ("--net", net)]
    result = CliRunner().invoke(
        app, ["route", str(main), "--chipdb", str(chipdb), *options]
    )
    assert (result.exit_code, result.stdout) == (1, "")
    place = main if line is None else f"{main}:{line}"
    assert result.stderr == f"{place}: {message}\n"


def test_fault_in_a_macro_names_the_call(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    main = _write_library(tmp_path, "SPEED = WARP")
    library = tmp_path / "lib.fasmpp"
    message = (
        "setting SPEED of Bel PAD_X0Y0 has no option WARP. Its options are FAST, SLOW"
    )
    with pytest.raises(DesignError) as caught:
        compile_design(load_design(main, device=device), device=device)
    place = f"line 5 of {library} (via u = m(...) on line 4)"
    assert str(caught.value) == f"{place}: {message}"
    (fault,) = caught.value.diagnostics
    assert (fault.file, fault.via) == (library, (Via(call="u = m(...)", line=4),))

    command = ["compile", str(main), "--chipdb", str(chipdb)]
    result = CliRunner().invoke(app, command)
    assert result.stderr == f"{library}:5 (via u = m(...) on line 4): {message}\n"
    result = CliRunner().invoke(app, [*command, "--json"])
    assert json.loads(result.stderr) == [
        {
            "message": message,
            "line": 5,
            "code": "unknown-option",
            "suggestions": [],
            "file": str(library),
            "via": [{"call": "u = m(...)", "line": 4}],
        }
    ]


@pytest.mark.parametrize(
    ("command", "statements", "fault"),
    [
        pytest.param(
            "compile",
            "a = MIX_X0Y0 {}\nb = MIX_X0Y0 {}\n",
            ":4: Bel MIX_X0Y0 is already configured on line 3. "
            "Put all its entries there",
            id="second-configuration",
        ),
        pytest.param(
            "compile",
            "a = PAD_X0Y0 {}\na.Z ~> INT_X0Y0/MEET\n",
            ":4: the path from a.Z to INT_X0Y0/MEET is open. Run `route` to fill it, "
            "or write its steps",
            id="open-gap",
        ),
        pytest.param(
            "upgrade",
            "",
            ": the design already has version 2. Use the design as it is",
            id="upgrade",
        ),
    ],
)
def test_cli_names_a_fault_of_version_2(
    chipdb: Path, tmp_path: Path, command: str, statements: str, fault: str
) -> None:
    main = _write_files(tmp_path, {"a.fasmpp": statements})
    result = CliRunner().invoke(app, [command, str(main), "--chipdb", str(chipdb)])
    assert (result.exit_code, result.stdout) == (1, "")
    assert result.stderr == f"{main}{fault}\n"


def test_properties_pick_the_parts_of_an_item() -> None:
    items = [item for item in _version_2_items() if isinstance(item, Instance | Net)]
    mix, _, _, data, zero = items
    assert isinstance(mix, Instance)
    assert isinstance(data, Net)
    assert isinstance(zero, Net)
    assert mix.lines == parse_string("INIT[1:0] = 1").lines
    pip = PipName(tile="T", source="A", destination="B")
    kinds = (Outpin(Pin("a", "Q")), Inpin(Pin("b", "D")), pip)
    listed = Net("n", None, statements=tuple(map(NetStatement, kinds)))
    assert listed.source == Pin("a", "Q")
    assert (listed.sinks, listed.pips) == ((Pin("b", "D"),), (pip,))
    assert (data.source, data.sinks, data.pips) == (None, (), ())
    assert (zero.source, zero.sinks, zero.pips) == (Constant.GND, (), ())
    assert Net(name="open", constant=None, statements=()).source is None


@pytest.mark.parametrize(
    ("number", "message"),
    [
        (
            Number(16, ValueFormat.VERILOG_HEX, width=4),
            "16 does not fit in its declared width 4",
        ),
        (Number(1, width=4), "cannot declare the width 4"),
    ],
)
def test_number_that_no_text_gives_is_not_written(
    device: Device, number: Number, message: str
) -> None:
    mix = Instance("i", "MIX", "MIX_X0Y0", statements=(Setting("TABLE", number),))
    design = Design(Header(Version.V2, "d", "part-1"), items=(mix,))
    with pytest.raises(FasmValidationError, match=message):
        write_design(design, device=device)


def test_function_of_any_depth_is_read_and_written(
    device: Device, tmp_path: Path
) -> None:
    function: Expression = Input("A1")
    for _ in range(10_000):
        function = Or(function, Input("A2"))
    lut = Lut("ALUT", "O6", function)
    instance = Instance("i", "SLICEL", "SLICE_X3Y0", statements=(lut,))
    design = Design(Header(Version.V2, "d", "part-1"), items=(instance,))
    text = write_design(design, device=device).text
    assert text.count(" | A2") == 10_000
    loaded = load_text(text, folder=tmp_path, device=device)
    assert write_design(loaded, device=device).text == text


_VERSION_2_DESIGNS = [
    pytest.param(
        "device",
        """\
fasmpp 2
design demo for "part-1"
ff = SLICE_X2Y0 {
  AFF.ZINI = ON
}
lut = SLICE_X3Y0 {
  ALUT.O6 = A1 & A2
}
q = ff.AQ -> INT_X0Y0/B -> lut.AX
""",
        """\
{ part = "part-1" }
INT_X0Y0.SLICEL_X0.AFF.ZINI
INT_X0Y0.SLICEL_X1.ALUT.INIT[3:0] = 4'h8
# net q
INT_X0Y0.B.A
INT_X0Y0.C.B
""",
        id="two-tile",
    ),
    pytest.param(
        "source_first",
        """\
fasmpp 2
design demo for "part-b"
ff = X0Y0.`A.FF` {
  ENABLE = ON
}
lut = X1Y0.A {
  LUT.O = I0 & I1 & I2 & I3
}
q = ff.Q -> X0Y0/OUT -> lut.I0
""",
        """\
{ part = "part-b" }
X0Y0.A.FF.ENABLE
X1Y0.A.INIT[15:0] = 16'h8000
# net q
X0Y0.Q.OUT
X1Y0.IN.I0
""",
        id="source-first",
    ),
]


@pytest.mark.parametrize(("fabric", "text", "fasm"), _VERSION_2_DESIGNS)
def test_version_2_compiles_to_fasm(
    request: pytest.FixtureRequest, tmp_path: Path, fabric: str, text: str, fasm: str
) -> None:
    device = request.getfixturevalue(fabric)
    design = load_text(text, folder=tmp_path, device=device)
    compiled = compile_design(design, device=device)
    assert compiled.to_string() == fasm
    occupancy = occupy(design, device=device)
    assert sorted(occupancy.sites.values()) == ["ff", "lut"]
    assert len(occupancy.drivers) == 3


@pytest.mark.parametrize(
    ("fabric", "part", "tile", "wire", "sites"),
    [
        pytest.param(
            "device", "part-1", "INT_X0Y0", "C", ["SLICE_X2Y0"], id="two-tile"
        ),
        pytest.param(
            "source_first", "part-b", "X0Y0", "OUT", ["X0Y0.A.FF"], id="source-first"
        ),
    ],
)
def test_occupancy_names_what_is_prohibited(
    request: pytest.FixtureRequest,
    tmp_path: Path,
    fabric: str,
    part: str,
    tile: str,
    wire: str,
    sites: list[str],
) -> None:
    device: Device = request.getfixturevalue(fabric)
    header = f'fasmpp 2\ndesign d for "{part}"\n'
    nodes = [device.node(device.wire(tile=device.tile(tile), name=wire))]
    named = [device.site(site) for site in sites]
    prohibit = f"prohibit(region({tile}, {tile}))\n"
    for statement, expected in [("", False), (prohibit, True)]:
        design = load_text(header + statement, folder=tmp_path, device=device)
        occupancy = occupy(design, device=device)
        assert [occupancy.is_prohibited(node) for node in nodes] == [expected]
        assert [occupancy.is_site_prohibited(site) for site in named] == [expected]


@pytest.mark.parametrize(
    "text",
    [
        'net "a" {\n}\n',
        'net "a" gnd {\n  outpin "x" A\n}\n',
        'inst "a" SLICEL {\n}\n',
        'fasmpp 1\nnet "a" gnd {\n}\n',
    ],
)
def test_malformed_statements_are_rejected(text: str) -> None:
    with pytest.raises(FasmSyntaxError):
        parse_design(text)


def test_unknown_version_is_rejected() -> None:
    with pytest.raises(FasmValidationError, match="version 3"):
        parse_design('fasmpp 3\ndesign "a" part "b"\n')


def test_design_compiles_to_fasm(device: Device) -> None:
    assert compile_design(parse_design(_DESIGN), device=device).to_string() == _FASM


def test_constant_net_starts_at_tie_offs(device: Device) -> None:
    design = parse_design('net "zero" gnd {\n  pip INT_X0Y0 GND -> B\n}\n')
    fasm = compile_design(design, device=device)
    assert [f.name for f in fasm.features()] == ["INT_X0Y0.B.GND"]


@pytest.mark.parametrize(
    ("old", "new", "fault"),
    [
        ('part "part-1"', 'part "other"', "targets other, but the device is part-1"),
        ("LUT.INIT[0]", "LUT.TYPO", "no feature 'LUT.TYPO'"),
        ("  AFF.ZINI", "  AFF.TYPO", "line 4: .*no feature"),
        ("SLICE_X2Y0", "SLICE_X9Y9", "line 4: the device has no Bel"),
        ("SLICEL at SLICE_X2Y0", "SLICEM at SLICE_X2Y0", "line 4: .* is a SLICEL"),
        ("SLICE_X3Y0", "SLICE_X2Y0", "line 7: Bel SLICE_X2Y0 already holds 'ff'"),
        ('inst "lut"', 'inst "ff"', "line 7: cell 'ff' is placed twice"),
        ('inpin "lut"', 'inpin "typo"', "line 12: no cell is called 'typo'"),
        (
            "inpin",
            "pip INT_X0Y0 VCC -> B\n  inpin",
            "PIP INT_X0Y0 VCC -> B of net 'q' already",
        ),
        ("  pip INT_X0Y0 A -> B\n", "", "line 13: net 'q' does not reach PIP"),
        ("  pip INT_X0Y0 B -> C", " ", "line 12: net 'q' does not reach pin"),
        ("A -> B", "B -> A", "line 13: the device has no PIP from INT_X0Y0/B"),
        ("LUT_OUT -> CLK_IN", "LUT_IN -> LUT_OUT", "line 18: .*the Bel of 'lut'"),
        ("INT_X0Y0.LUT.INIT[0]", "INT_X0Y0.B.A", "line 13: .*INT_X0Y0.B.A already"),
    ],
)
def test_faulty_design_does_not_compile(
    device: Device, old: str, new: str, fault: str
) -> None:
    assert old in _DESIGN
    with pytest.raises(DesignError, match=fault):
        compile_design(parse_design(_DESIGN.replace(old, new, 1)), device=device)


def test_part_must_be_one_that_the_device_serves(source_first: Device) -> None:
    header = 'fasmpp 1\ndesign "top" part "{}"\n'
    compile_design(parse_design(header.format("part-b")), device=source_first)
    fault = "targets part-1, but the device serves part-a, part-b"
    with pytest.raises(DesignError, match=fault):
        compile_design(parse_design(header.format("part-1")), device=source_first)


def test_one_missing_pip_is_one_fault(device: Device) -> None:
    text = _DESIGN.replace("  pip INT_X0Y0 A -> B\n", "")
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(text), device=device)
    assert [fault.line for fault in caught.value.diagnostics] == [13]


@pytest.mark.parametrize(
    ("old", "new", "line", "suggestions"),
    [
        ("  pip INT_X0Y0 A -> B\n", "", 13, ["INT_X0Y0 A -> B"]),
        ("A -> B", "A -> TYPO", 14, ["INT_X0Y0 A -> B"]),
        ("INT_X0Y0 A -> B", "HALF_X0Y1 A -> B", 14, ["INT_X0Y0 A -> B"]),
        (
            "  pip INT_X0Y0 B -> C  # no bits\n",
            "",
            12,
            ["INT_X0Y0 B -> C", "INT_X0Y0 A -> C"],
        ),
        ("  pip INT_X0Y0 LUT_OUT -> CLK_IN\n", "", 18, ["INT_X0Y0 LUT_OUT -> CLK_IN"]),
        ('  outpin "ff" AQ\n', '  outpin "ff" TYPO\n', 13, []),
    ],
)
def test_break_suggests_the_pips_that_join_it(
    device: Device, old: str, new: str, line: int, suggestions: list[str]
) -> None:
    assert old in _DESIGN
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(_DESIGN.replace(old, new, 1)), device=device)
    (fault,) = [f for f in caught.value.diagnostics if f.line == line]
    assert "does not reach" in fault.message
    assert sorted(map(str, fault.suggestions)) == sorted(suggestions)


_SINK = 'inst "x" SLICEL at SLICE_X3Y0 {\n}\n'


@pytest.mark.parametrize(
    ("text", "suggestions"),
    [
        ('net "n" gnd {\n  pip INT_X0Y0 B -> C\n}\n', ["INT_X0Y0 GND -> B"]),
        (
            'net "n" gnd {\n  pip INT_X0Y0 B -> C\n}\n'
            'net "v" vcc {\n  pip INT_X0Y0 VCC -> B\n}\n',
            [],
        ),
        (f'{_SINK}net "n" vcc {{\n  inpin "x" AX\n}}\n', []),
        (
            f'{_SINK}inst "buffer" BUFHCE at BUFHCE_X1Y13 {{\n}}\n'
            'net "n" {\n  outpin "x" A\n  inpin "buffer" O\n'
            "  pip INT_X0Y0 LUT_OUT -> CLK_IN\n}\n",
            [],
        ),
    ],
    ids=[
        "tie-off",
        "driven by a later net",
        "undocumented",
        "through an occupied Bel",
    ],
)
def test_suggestions_would_compile(
    device: Device, text: str, suggestions: list[str]
) -> None:
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(text), device=device)
    found = [str(pip) for f in caught.value.diagnostics for pip in f.suggestions]
    assert found == suggestions


def test_fault_writes_a_pip_as_version_1_does(device: Device) -> None:
    text = 'net "n" gnd {\n  pip INT_X0Y0 B -> C\n}\n'
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(text), device=device)
    message = str(caught.value)
    assert message.endswith(". To connect it, add pip INT_X0Y0 GND -> B")


def test_loop_without_a_driver_is_rejected(device: Device) -> None:
    loop = "  pip INT_X0Y0 LONG0 -> LONG1\n  pip INT_X0Y0 LONG1 -> LONG0\n"
    with pytest.raises(DesignError, match="does not reach PIP INT_X0Y0 LONG0"):
        compile_design(parse_design(f'net "x" gnd {{\n{loop}}}\n'), device=device)


def test_every_fault_is_listed(device: Device) -> None:
    text = _DESIGN.replace("AFF.ZINI", "AFF.TYPO").replace('inpin "lut"', 'inpin "x"')
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(text), device=device)
    assert [fault.line for fault in caught.value.diagnostics] == [4, 12]


def test_cli_compile(chipdb: Path, tmp_path: Path) -> None:
    path = tmp_path / "demo.fasmpp"
    command = ["compile", str(path), "--chipdb", str(chipdb)]
    path.write_text(_DESIGN, encoding="utf-8")
    assert CliRunner().invoke(app, command).stdout == _FASM

    path.write_text(_DESIGN.replace("AFF.ZINI", "AFF.TYPO"), encoding="utf-8")
    result = CliRunner().invoke(app, command)
    assert result.exit_code == 1
    assert result.stdout == ""
    assert f"{path}:5: " in result.stderr


@pytest.mark.parametrize(
    ("old", "new", "faults"),
    [
        (
            "  pip INT_X0Y0 A -> B\n",
            "",
            [
                {
                    "message": "net 'q' does not reach PIP INT_X0Y0 B -> C",
                    "line": 13,
                    "code": "unreached-pip",
                    "suggestions": [
                        {"tile": "INT_X0Y0", "source": "A", "destination": "B"}
                    ],
                }
            ],
        ),
        (
            'outpin "ff" AQ',
            "outpin",
            [
                {
                    "message": "Parse error - unexpected end of line at line 11, "
                    "column 9, expected a quoted name",
                    "line": None,
                    "code": "syntax",
                    "suggestions": [],
                }
            ],
        ),
        (
            'fasmpp 1\ndesign "demo" part "part-1"\n',
            "",
            [
                {
                    "message": "no design statement names a part",
                    "line": None,
                    "code": "invalid-text",
                    "suggestions": [],
                }
            ],
        ),
    ],
)
def test_cli_compile_writes_faults_as_json(
    chipdb: Path, tmp_path: Path, old: str, new: str, faults: list[dict[str, object]]
) -> None:
    path = tmp_path / "demo.fasmpp"
    path.write_text(_DESIGN.replace(old, new), encoding="utf-8")
    command = ["compile", str(path), "--chipdb", str(chipdb), "--json"]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == 1
    assert result.stdout == ""
    assert json.loads(result.stderr) == faults


def test_cli_compile_without_fasm_names_writes_a_fault_as_json(
    tmp_path: Path,
) -> None:
    design, chipdb = tmp_path / "demo.fasmpp", tmp_path / "chipdb.bin"
    design.write_text(_DESIGN, encoding="utf-8")
    chipdb.write_bytes(b"no chip data")
    command = ["compile", str(design), "--chipdb", str(chipdb), "--json"]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == 1
    (fault,) = json.loads(result.stderr)
    assert (fault["line"], fault["code"]) == (None, "device-database")


@pytest.mark.parametrize(
    ("direction", "wire", "expected"),
    [
        ("downhill", "A", "INT_X0Y0/A -> B\nINT_X0Y0/A -> C  # hint\n"),
        ("uphill", "CLK_IN", "INT_X0Y0/LUT_OUT -> CLK_IN  # always\n"),
    ],
)
def test_cli_query(chipdb: Path, direction: str, wire: str, expected: str) -> None:
    command = ["query", direction, "INT_X0Y0", wire, "--chipdb", str(chipdb)]
    assert CliRunner().invoke(app, command).stdout == expected


def test_cli_query_rejects_an_unknown_wire(chipdb: Path) -> None:
    command = ["query", "uphill", "INT_X0Y0", "TYPO", "--chipdb", str(chipdb)]
    result = CliRunner().invoke(app, command)
    assert result.exit_code == 1
    assert "no wire 'TYPO'" in result.stderr
