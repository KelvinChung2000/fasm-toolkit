"""FASM++ parsing and compilation."""

import json
from dataclasses import replace
from pathlib import Path

import pytest
from conftest import EXAMPLES, example
from typer.testing import CliRunner

from fasm_toolkit import (
    Annotation,
    Constant,
    Design,
    DesignError,
    Device,
    FasmError,
    FasmLine,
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
    elaborate_design,
    load_design,
    occupy,
    parse_design,
    parse_design_file,
    parse_string,
    route_design,
)
from fasm_toolkit.cli import app
from fasm_toolkit.design import (
    And,
    Chain,
    Comment,
    Direction,
    EveryCopy,
    Expression,
    Hop,
    Import,
    Inpin,
    Input,
    Item,
    Link,
    Lut,
    Macro,
    NetStatement,
    Not,
    Number,
    Or,
    Outpin,
    Port,
    PortSlice,
    Region,
    Reserve,
    Route,
    Setting,
    Steps,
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
fasmpp 2 # language
design top for "p" # board

TOP.FEATURE

inst l0 = SLICEL(SLICE_X64Y56) { # logic
  AFFMUX: O6
  IO: "1.0" # volts
  ALUT.INIT: 64'hF0F0
  DELAY: 3
  ALUT.O6 = A1 & ~A2 | A3 ^ (A4 | 1'b0) # one
  # own line
  AFF.ZINI
} # end of l0

net n { # data
  INT_R_X41Y56/LOGIC_OUTS4 -> SE6BEG0 -> OLOGIC_X1Y51(D1 -> OQ) -> io.O
  # branch
  outpin l0.AQ # driver
  inpin l0.A3
  pip INT_R_X41Y56/A -> B
  l0.AQ -> INT_R_X41Y57/A
} # end of n
net z = 1'b0 -> INT_R_X41Y50/GFAN1
"""


def test_version_2_statements_become_typed_items() -> None:
    design = parse_design(_VERSION_2)
    q, a3 = Pin(instance="l0", name="AQ"), Pin(instance="l0", name="A3")
    pip = PipName(tile="INT_R_X41Y56", source="A", destination="B")
    a4_or_0 = Or(Input("A4"), False)
    instance = Instance(
        name="l0",
        kind="SLICEL",
        place="SLICE_X64Y56",
        comment=" logic",
        statements=(
            Setting("AFFMUX", "O6"),
            Setting("IO", "1.0", comment=" volts"),
            Setting("ALUT.INIT", Number(0xF0F0, ValueFormat.VERILOG_HEX, width=64)),
            Setting("DELAY", Number(3)),
            Lut(
                "ALUT",
                "O6",
                Or(And(Input("A1"), Not(Input("A2"))), Xor(Input("A3"), a4_or_0)),
                comment=" one",
            ),
            *parse_string("# own line\nAFF.ZINI").lines,
        ),
        closing_comment=" end of l0",
    )
    data = Net(
        name="n",
        constant=None,
        comment=" data",
        statements=(
            NetStatement(
                Route(
                    start=WireName(tile="INT_R_X41Y56", wire="LOGIC_OUTS4"),
                    hops=(
                        Hop(WireStep(tile=None, wire="SE6BEG0")),
                        Hop(Through(site="OLOGIC_X1Y51", entry="D1", exit="OQ")),
                        Hop(Pin(instance="io", name="O")),
                    ),
                )
            ),
            NetStatement(None, comment=" branch"),
            NetStatement(Outpin(q), comment=" driver"),
            NetStatement(Inpin(a3)),
            NetStatement(pip),
            NetStatement(Route(start=q, hops=(Hop(WireStep("INT_R_X41Y57", "A")),))),
        ),
        closing_comment=" end of n",
    )
    zero = Route(start=Constant.GND, hops=(Hop(WireStep("INT_R_X41Y50", "GFAN1")),))
    assert design == Design(
        header=Header(
            version=Version.V2,
            name="top",
            part="p",
            version_comment=" language",
            design_comment=" board",
        ),
        items=(
            *parse_string("TOP.FEATURE").lines,
            instance,
            data,
            Net(name="z", constant=None, statements=(NetStatement(zero),)),
        ),
    )
    assert design.to_string() == _VERSION_2


@pytest.mark.parametrize("comment", [None, " note"])
@pytest.mark.parametrize(
    "statement",
    [Setting("A", "B"), Setting("A", Number(1)), Lut("L", "O", Input("A1"))],
)
def test_annotations_of_a_statement_survive_the_text(
    statement: Setting | Lut, comment: str | None
) -> None:
    annotations = (Annotation("cell", r"u\"ff"), Annotation("b", "2"))
    statement = replace(statement, annotations=annotations, comment=comment)
    instance = Instance("i", "S", "X", statements=(statement,))
    design = Design(header=Header(Version.V2, "d", "p"), items=(instance,))
    text = design.to_string()
    assert r' { cell = "u\"ff", b = "2" }' in text
    assert parse_design(text) == design
    assert design != parse_design(text.replace(', b = "2"', ""))


def test_version_2_statements_keep_their_lines() -> None:
    _, instance, data, _ = parse_design(_VERSION_2).items
    assert isinstance(instance, Instance)
    assert isinstance(data, Net)
    settings = [s.line for s in instance.statements if isinstance(s, Setting | Lut)]
    assert (instance.line, settings) == (6, [7, 8, 9, 10, 11])
    assert (data.line, [s.line for s in data.statements]) == (16, [*range(17, 23)])


_MACROS = """\
fasmpp 2
design top for "part-1"

import "a.fasmpp" # library
import "cpu.fasmpp" as cpu

macro m<i> { # logic
  # own line
  inst i = S(X)
  port a[0] = T/W as a
  port q = i.Q
  inst p = o(Y)
  chain p.co -> p.ci
} # end

inst u = m([X, Y]) # two

chain u.a[3:1] -> u.b[2:0]

inst s = m<4, up: 1>(X)
inst r = m<right: 2>(s[3])

reserve X # site
reserve T/W
reserve T..U except [A, B]

net n = u[0].q ~> T/A -> [u[*].a[0], i.D]
"""


def _macro_items() -> tuple[Item, ...]:
    """The items of ``_MACROS``."""
    route = Route(
        start=Pin("u[0]", "q"),
        hops=(
            Hop(WireStep("T", "A"), Link.GAP),
            Hop((EveryCopy("u", "a[0]"), Pin("i", "D"))),
        ),
    )
    source = Macro(
        name="m",
        anchor="i",
        items=(
            Comment(" own line"),
            Instance(name="i", kind="S", place="X", statements=()),
            Net("a", None, statements=(), port=Port("a[0]", WireName("T", "W"))),
            Net("q", None, statements=(), port=Port("q", Pin("i", "Q"))),
            Instance(name="p", kind="o", place="Y"),
            Chain("p", source=PortSlice("co"), destination=PortSlice("ci")),
        ),
        comment=" logic",
        closing_comment=" end",
    )
    return (
        Import("a.fasmpp", comment=" library"),
        Import("cpu.fasmpp", prefix="cpu"),
        source,
        Instance("u", "m", place=("X", "Y"), comment=" two"),
        Chain("u", source=PortSlice("a", (3, 1)), destination=PortSlice("b", (2, 0))),
        Instance("s", "m", place=Steps("X", Direction.UP, distance=1, count=4)),
        Instance("r", "m", place=Steps("s[3]", Direction.RIGHT, distance=2)),
        Reserve("X", comment=" site"),
        Reserve(WireName("T", "W")),
        Reserve(Region("T", "U", except_wires=("A", "B"))),
        Net("n", None, statements=(NetStatement(route),)),
    )


def test_macro_statements_become_typed_items() -> None:
    design = parse_design(_MACROS)
    built = Design(header=design.header, items=_macro_items())
    assert design == built
    assert design.to_string() == built.to_string() == _MACROS


def test_macro_statements_keep_their_lines() -> None:
    _, _, source, *items = parse_design(_MACROS).items
    assert isinstance(source, Macro)
    assert [item.line for item in source.items] == [8, 9, 10, 11, 12, 13]
    assert [
        source.line,
        *(item.line for item in items if not isinstance(item, FasmLine)),
    ] == [
        7,
        *(16, 18, 20, 21, 23, 24, 25, 27),
    ]


@pytest.mark.parametrize(
    ("item", "message"),
    [
        (Reserve(3), "is not a str, WireName or Region"),
        (
            Macro("m", "i", items=(Reserve("X"),)),
            "is not an Instance, Net, Chain or Comment",
        ),
        (
            Net("n", None, statements=(), port=Port("a", "T")),
            "is not a WireName or Pin",
        ),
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
        (
            Net(
                "n",
                None,
                statements=(NetStatement(Route(Constant.GND, hops=(Hop(("T",)),))),),
            ),
            "is not a Pin or EveryCopy",
        ),
        (Instance("i", "S", place=3), "is not a str, a tuple of str or Steps"),
        (Instance("i", "S", place=Steps("X", "up")), "is not a Direction"),
    ],
)
def test_item_that_no_text_gives_is_not_written(item: Item, message: str) -> None:
    with pytest.raises(TypeError, match=message):
        Design(header=None, items=(item,)).to_string()


def _write_files(folder: Path, files: dict[str, str]) -> Path:
    """Write version 2 files with these items. Return the path of the first."""
    for name, items in files.items():
        path = folder / name
        path.parent.mkdir(exist_ok=True)
        path.write_text(f'fasmpp 2\ndesign "{name}" for "part-1"\n{items}')
    return folder / next(iter(files))


def test_load_design_puts_imported_items_in_the_import(
    device: Device, tmp_path: Path
) -> None:
    main = _write_files(
        tmp_path,
        {
            "top.fasmpp": 'import "lib/a.fasmpp" as x\ninst u = m(X)\n',
            "lib/a.fasmpp": "inst u = m(Y)\n",
        },
    )
    design = load_design(main)
    source, second = design.items
    assert isinstance(source, Import)
    assert source.imported is not None
    (first,) = source.imported.items
    assert first == Instance(name="x/u", kind="m", place="Y")
    assert second == Instance(name="u", kind="m", place="X")
    assert isinstance(first, Instance)
    assert isinstance(second, Instance)
    assert design.files == (main, tmp_path / "lib/a.fasmpp")
    assert (first.file, first.line, second.file, second.line) == (1, 3, 0, 4)
    assert (source.imported.file, source.imported.prefix) == (1, "x/")
    assert source.imported.header.name == "lib/a.fasmpp"
    assert design.to_string() == parse_design_file(main).to_string()
    assert parse_design_file(main).items[0] == Import("lib/a.fasmpp", prefix="x")
    with pytest.raises(DesignError) as caught:
        compile_design(design, device=device)
    assert [
        (fault.code, fault.file, fault.line) for fault in caught.value.diagnostics
    ] == [("unknown-kind", None, 4), ("unknown-kind", design.files[1], 3)]


_FAULTY_FILES = [
    pytest.param(
        {"a.fasmpp": 'import "b.fasmpp"\n'},
        FasmLoadError,
        ["b.fasmpp: the file cannot be read", "a.fasmpp imports it on line 3"],
        id="missing",
    ),
    pytest.param(
        {"a.fasmpp": 'import "b.fasmpp"\n', "b.fasmpp": 'import "a.fasmpp"\n'},
        FasmLoadError,
        ["b.fasmpp -> ", "a.fasmpp: the file imports itself"],
        id="cycle",
    ),
    pytest.param(
        {"a.fasmpp": 'import "b.fasmpp"\n', "b.fasmpp": "reserve 5\n"},
        FasmSyntaxError,
        ["b.fasmpp: unexpected '5' at line 3", "a.fasmpp imports it on line 3"],
        id="syntax",
    ),
    pytest.param(
        {"a.fasmpp": 'import "b.fasmpp"\n', "b.fasmpp": "A = 2\n"},
        FasmValidationError,
        ["b.fasmpp: line 3: value 2", "a.fasmpp imports it on line 3"],
        id="value",
    ),
]
_CODES = {
    FasmLoadError: "load",
    FasmSyntaxError: "syntax",
    FasmValidationError: "invalid-text",
}


@pytest.mark.parametrize(("files", "error", "parts"), _FAULTY_FILES)
def test_faulty_import_names_the_files(
    chipdb: Path,
    tmp_path: Path,
    files: dict[str, str],
    error: type[FasmError],
    parts: list[str],
) -> None:
    main = _write_files(tmp_path, files)
    with pytest.raises(error) as caught:
        load_design(main)
    for part in parts:
        assert part in str(caught.value)
    command = ["compile", str(main), "--chipdb", str(chipdb), "--json"]
    result = CliRunner().invoke(app, command)
    (fault,) = json.loads(result.stderr)
    assert (fault["message"], fault["code"]) == (str(caught.value), _CODES[error])


def test_fault_of_the_main_file_is_that_of_its_text(tmp_path: Path) -> None:
    main = _write_files(tmp_path, {"a.fasmpp": "reserve 5\n"})
    with pytest.raises(FasmSyntaxError) as of_text:
        parse_design_file(main)
    with pytest.raises(FasmSyntaxError) as of_file:
        load_design(main)
    assert str(of_file.value) == str(of_text.value)


def _write_library(folder: Path, statement: str) -> Path:
    """Write a design with a copy of a macro from another file. Return its path."""
    source = (
        "macro m<i> {\n"
        "  inst i = PAD(PAD_X0Y0) {\n"
        f"    {statement}\n"
        "  }\n"
        "  port z = i.Z {\n"
        "  }\n"
        "}\n"
    )
    items = (
        'import "lib.fasmpp" as lib\n'
        "inst u = lib/m(PAD_X0Y0)\n"
        "net n {\n"
        "  u.z -> INT_X0Y0/TWIN0 -> MEET\n"
        "}\n"
    )
    return _write_files(folder, {"top.fasmpp": items, "lib.fasmpp": source})


_WITHOUT_MACROS = """\
fasmpp 2
design top.fasmpp for "part-1"

inst u/i = PAD(PAD_X0Y0) {
  SPEED: FAST
}

net n = u/i.Z -> INT_X0Y0/TWIN0 -> MEET
"""


def test_elaborate_writes_out_the_copies(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    main = _write_library(tmp_path, "SPEED: FAST")
    design = load_design(main)
    flat = elaborate_design(design, device=device)
    assert flat.items == parse_design(_WITHOUT_MACROS).items
    compiled = compile_design(flat, device=device)
    assert compile_design(design, device=device).lines == compiled.lines
    command = ["elaborate", str(main), "--chipdb", str(chipdb)]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (0, _WITHOUT_MACROS)


_KEPT_IMPORT = """\
fasmpp 2
design top.fasmpp for "part-1"

import "lib.fasmpp" as lib # pads

net n {
  # kept
  STATEMENT
}
"""


@pytest.mark.parametrize(
    ("command", "before"),
    [
        pytest.param("route", "lib/i.Z ~> INT_X0Y0/MEET", id="route"),
        pytest.param(
            "upgrade",
            "outpin lib/i.Z\n  pip INT_X0Y0/PAD_OUT -> TWIN0\n"
            "  pip INT_X0Y0/TWIN0 -> MEET",
            id="upgrade",
        ),
    ],
)
def test_cli_keeps_the_import(
    chipdb: Path, tmp_path: Path, command: str, before: str
) -> None:
    library = "inst i = PAD(PAD_X0Y0) {\n}\n"
    main = _write_files(tmp_path, {"top.fasmpp": "", "lib.fasmpp": library})
    main.write_text(_KEPT_IMPORT.replace("STATEMENT", before))
    after = "lib/i.Z -> INT_X0Y0/TWIN0 -> MEET"
    for _ in range(2):
        result = CliRunner().invoke(app, [command, str(main), "--chipdb", str(chipdb)])
        assert (result.exit_code, result.stderr) == (0, "")
        assert result.stdout == _KEPT_IMPORT.replace("STATEMENT", after)
        main.write_text(result.stdout)


_OPEN = """\
fasmpp 2
design d for "part-1"

inst i = PAD(PAD_X0Y0)
inst o = MIX(MIX_X0Y0)

net n {
  # to the table
  i.Z ~> INT_X0Y0/MEET # near
}
net m = o.O ~> INT_X0Y0/B
"""

_FILLED = _OPEN.replace("i.Z ~> INT_X0Y0/MEET", "i.Z -> INT_X0Y0/TWIN0 -> MEET")
_NO_PATH = (
    "no path leads from o.O to INT_X0Y0/B. PIPs that need features in other tiles "
    "are not searched. Write the steps, or choose another end"
)


def test_route_fills_the_gaps_of_the_named_nets(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    routed = route_design(parse_design(_OPEN), device=device, nets=["n*"])
    assert routed.to_string() == _FILLED
    main = tmp_path / "open.fasmpp"
    main.write_text(_OPEN)
    command = ["route", str(main), "--chipdb", str(chipdb), "--net", "n"]
    result = CliRunner().invoke(app, command)
    assert (result.exit_code, result.stdout) == (0, _FILLED)


@pytest.mark.parametrize(
    ("nets", "line", "code", "message"),
    [
        pytest.param([], 11, "no-path", _NO_PATH, id="no-path"),
        pytest.param(
            ["x*"],
            None,
            "unknown-net",
            "no net is called 'x*'. Correct the name, or put `*` for any text",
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
    with pytest.raises(DesignError) as caught:
        route_design(parse_design(_OPEN), device=device, nets=nets)
    (fault,) = caught.value.diagnostics
    assert (fault.message, fault.code, fault.line) == (message, code, line)
    main = tmp_path / "open.fasmpp"
    main.write_text(_OPEN)
    options = [option for net in nets for option in ("--net", net)]
    result = CliRunner().invoke(
        app, ["route", str(main), "--chipdb", str(chipdb), *options]
    )
    assert (result.exit_code, result.stdout) == (1, "")
    place = main if line is None else f"{main}:{line}"
    assert result.stderr == f"{place}: {message}\n"


def test_fault_of_a_copy_names_both_places(
    device: Device, chipdb: Path, tmp_path: Path
) -> None:
    main = _write_library(tmp_path, "SPEED: WARP")
    library = tmp_path / "lib.fasmpp"
    message = (
        "setting SPEED of site PAD_X0Y0 has no option WARP. Its options are FAST, SLOW"
    )
    with pytest.raises(DesignError) as caught:
        compile_design(load_design(main), device=device)
    place = f"line 5 of {library} (via inst u on line 4)"
    assert str(caught.value) == f"{place}: {message}"
    (fault,) = caught.value.diagnostics
    assert (fault.file, fault.via) == (library, (Via(copy="u", line=4),))

    command = ["compile", str(main), "--chipdb", str(chipdb)]
    result = CliRunner().invoke(app, command)
    assert result.stderr == f"{library}:5 (via inst u on line 4): {message}\n"
    result = CliRunner().invoke(app, [*command, "--json"])
    assert json.loads(result.stderr) == [
        {
            "message": message,
            "line": 5,
            "code": "unknown-option",
            "suggestions": [],
            "file": str(library),
            "via": [{"copy": "u", "line": 4}],
        }
    ]


@pytest.mark.parametrize(
    ("command", "fault"),
    [
        pytest.param(
            "elaborate",
            "3: the anchor 'i' of macro 'm' is not one of its instances. "
            "There are no instances",
            id="elaborate",
        ),
        pytest.param(
            "upgrade",
            "3: `macro` has no place in an upgraded design. Run `elaborate` first, "
            "which writes out what it stands for",
            id="upgrade",
        ),
    ],
)
def test_cli_refuses_a_macro(
    chipdb: Path, tmp_path: Path, command: str, fault: str
) -> None:
    main = _write_files(tmp_path, {"a.fasmpp": "macro m<i> {\n}\n"})
    result = CliRunner().invoke(app, [command, str(main), "--chipdb", str(chipdb)])
    assert (result.exit_code, result.stdout) == (1, "")
    assert result.stderr == f"{main}:{fault}\n"


def test_properties_pick_what_version_1_has() -> None:
    _, instance, data, zero = parse_design(_VERSION_2).items
    assert isinstance(instance, Instance)
    assert isinstance(data, Net)
    assert isinstance(zero, Net)
    assert instance.lines == parse_string("# own line\nAFF.ZINI").lines
    assert data.source == Pin(instance="l0", name="AQ")
    assert data.sinks == (Pin(instance="l0", name="A3"),)
    assert data.pips == (PipName(tile="INT_R_X41Y56", source="A", destination="B"),)
    assert (zero.source, zero.sinks, zero.pips) == (Constant.GND, (), ())
    assert Net(name="open", constant=None, statements=()).source is None


@pytest.mark.parametrize(
    ("statement", "error", "message"),
    [
        (
            Setting("A", Number(16, ValueFormat.VERILOG_HEX, width=4)),
            FasmValidationError,
            "16 does not fit in its declared width 4",
        ),
        (
            Setting("A", Number(1, width=4)),
            FasmValidationError,
            "cannot declare the width 4",
        ),
        (Setting("A", 1), TypeError, "is not a str or a Number"),
        (Lut("A", "O", "A1"), TypeError, "is not an expression"),
    ],
)
def test_statement_that_no_text_gives_is_not_written(
    statement: Setting | Lut, error: type[Exception], message: str
) -> None:
    instance = Instance(name="i", kind="S", place="X", statements=(statement,))
    with pytest.raises(error, match=message):
        Design(header=None, items=(instance,)).to_string()


def test_function_of_any_depth_is_read_and_written() -> None:
    function: Expression = Input("A")
    for _ in range(10_000):
        function = Or(function, Input("B"))
    instance = Instance("i", "S", "X", statements=(Lut("L", "O", function),))
    design = Design(header=Header(Version.V2, "d", "p"), items=(instance,))
    text = design.to_string()
    assert text.count(" | B") == 10_000
    assert parse_design(text).to_string() == text


_VERSION_2_DESIGNS = [
    pytest.param(
        "device",
        """\
fasmpp 2
design demo for "part-1"
inst ff = SLICEL(SLICE_X2Y0) {
  AFF.ZINI: ON
}
inst lut = SLICEL(SLICE_X3Y0) {
  ALUT.O6 = A1 & A2
}
net q {
  ff.AQ -> INT_X0Y0/B -> lut.AX
}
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
inst ff = FF(X0Y0.A.FF) {
  ENABLE: ON
}
inst lut = LUT4(X1Y0.A) {
  LUT.O = I0 & I1 & I2 & I3
}
net q {
  ff.Q -> X0Y0/OUT -> lut.I0
}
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
    request: pytest.FixtureRequest, fabric: str, text: str, fasm: str
) -> None:
    device = request.getfixturevalue(fabric)
    design = parse_design(text)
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
def test_occupancy_names_what_is_reserved(
    request: pytest.FixtureRequest,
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
    for reserve, expected in [("", False), (f"reserve {tile}..{tile}\n", True)]:
        occupancy = occupy(parse_design(header + reserve), device=device)
        assert [occupancy.is_reserved(node) for node in nodes] == [expected]
        assert [occupancy.is_site_reserved(site) for site in named] == [expected]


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
        ("SLICE_X2Y0", "SLICE_X9Y9", "line 4: the device has no site"),
        ("SLICEL at SLICE_X2Y0", "SLICEM at SLICE_X2Y0", "line 4: .* is a SLICEL"),
        ("SLICE_X3Y0", "SLICE_X2Y0", "line 7: site SLICE_X2Y0 already holds 'ff'"),
        ('inst "lut"', 'inst "ff"', "line 7: instance 'ff' is placed twice"),
        ('inpin "lut"', 'inpin "typo"', "line 12: no instance is called 'typo'"),
        (
            "inpin",
            "pip INT_X0Y0 VCC -> B\n  inpin",
            "PIP INT_X0Y0 VCC -> B of net 'q' already",
        ),
        ("  pip INT_X0Y0 A -> B\n", "", "line 13: net 'q' does not reach PIP"),
        ("  pip INT_X0Y0 B -> C", " ", "line 12: net 'q' does not reach inpin"),
        ("A -> B", "B -> A", "line 13: the device has no PIP from INT_X0Y0/B"),
        ("LUT_OUT -> CLK_IN", "LUT_IN -> LUT_OUT", "line 18: .*the site of 'lut'"),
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
        "through an occupied site",
    ],
)
def test_suggestions_would_compile(
    device: Device, text: str, suggestions: list[str]
) -> None:
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(text), device=device)
    found = [str(pip) for f in caught.value.diagnostics for pip in f.suggestions]
    assert found == suggestions


@pytest.mark.parametrize(
    ("text", "statement"),
    [
        pytest.param(
            'net "n" gnd {\n  pip INT_X0Y0 B -> C\n}\n',
            "pip INT_X0Y0 GND -> B",
            id="version 1",
        ),
        pytest.param(
            'fasmpp 2\ndesign d for "part-1"\n'
            "net n = 1'b0 {\n  pip INT_X0Y0/B -> C\n}\n",
            "pip INT_X0Y0/GND -> B",
            id="version 2",
        ),
    ],
)
def test_fault_writes_a_pip_as_the_file_does(
    device: Device, text: str, statement: str
) -> None:
    with pytest.raises(DesignError) as caught:
        compile_design(parse_design(text), device=device)
    assert str(caught.value).endswith(f". To connect it, add {statement}")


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
        ("downhill", "A", "pip INT_X0Y0/A -> B\npip INT_X0Y0/A -> C  # hint\n"),
        ("uphill", "CLK_IN", "pip INT_X0Y0/LUT_OUT -> CLK_IN  # always\n"),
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
