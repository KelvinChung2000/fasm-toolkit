"""FASM++ parsing and compilation."""

import json
from pathlib import Path

import pytest
from conftest import EXAMPLES, example
from typer.testing import CliRunner

from fasm_toolkit import (
    Constant,
    Design,
    DesignError,
    Device,
    FasmSyntaxError,
    FasmValidationError,
    Header,
    Instance,
    Net,
    Pin,
    PipName,
    ValueFormat,
    Version,
    compile_design,
    occupy,
    parse_design,
    parse_string,
)
from fasm_toolkit.cli import app
from fasm_toolkit.design import (
    And,
    Expression,
    Inpin,
    Input,
    Lut,
    NetStatement,
    Not,
    Number,
    Or,
    Outpin,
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
                site_type="SLICEL",
                site="SLICE_X0Y0",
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
design "top" part "p" # board

TOP.FEATURE

inst "l0" SLICEL at SLICE_X64Y56 { # logic
  attr AFFMUX = O6
  attr IO = "1.0" # volts
  attr ALUT.INIT = 64'hF0F0
  attr DELAY = 3
  lut ALUT O6 = A1 & ~A2 | A3 ^ (A4 | 0) # one
  # own line
  AFF.ZINI
} # end of l0

net "n" { # data
  route INT_R_X41Y56 LOGIC_OUTS4 -> SE6BEG0 -> through OLOGIC_X1Y51 D1 OQ -> "io" O
  # branch
  outpin "l0" AQ # driver
  inpin "l0" A3
  pip INT_R_X41Y56 A -> B
  route "l0" AQ -> INT_R_X41Y57 A
} # end of n

net "z" gnd {
  route gnd -> INT_R_X41Y50 GFAN1
}
"""


def test_version_2_statements_become_typed_items() -> None:
    design = parse_design(_VERSION_2)
    q, a3 = Pin(instance="l0", name="AQ"), Pin(instance="l0", name="A3")
    pip = PipName(tile="INT_R_X41Y56", source="A", destination="B")
    a4_or_0 = Or(Input("A4"), False)
    instance = Instance(
        name="l0",
        site_type="SLICEL",
        site="SLICE_X64Y56",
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
                    steps=(
                        WireStep(tile=None, wire="SE6BEG0"),
                        Through(site="OLOGIC_X1Y51", entry="D1", exit="OQ"),
                        Pin(instance="io", name="O"),
                    ),
                )
            ),
            NetStatement(None, comment=" branch"),
            NetStatement(Outpin(q), comment=" driver"),
            NetStatement(Inpin(a3)),
            NetStatement(pip),
            NetStatement(Route(start=q, steps=(WireStep("INT_R_X41Y57", "A"),))),
        ),
        closing_comment=" end of n",
    )
    zero = Route(start=Constant.GND, steps=(WireStep("INT_R_X41Y50", "GFAN1"),))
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
            Net(name="z", constant=Constant.GND, statements=(NetStatement(zero),)),
        ),
    )
    assert design.to_string() == _VERSION_2


def test_version_2_statements_keep_their_lines() -> None:
    _, instance, data, _ = parse_design(_VERSION_2).items
    assert isinstance(instance, Instance)
    assert isinstance(data, Net)
    settings = [s.line for s in instance.statements if isinstance(s, Setting | Lut)]
    assert (instance.line, settings) == (6, [7, 8, 9, 10, 11])
    assert (data.line, [s.line for s in data.statements]) == (16, [*range(17, 23)])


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
    instance = Instance(name="i", site_type="S", site="X", statements=(statement,))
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
design "demo" part "part-1"
inst "ff" SLICEL at SLICE_X2Y0 {
  attr AFF.ZINI = ON
}
inst "lut" SLICEL at SLICE_X3Y0 {
  lut ALUT O6 = A1 & A2
}
net "q" {
  route "ff" AQ -> INT_X0Y0 B -> "lut" AX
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
design "demo" part "part-b"
inst "ff" FF at X0Y0.A.FF {
  attr ENABLE = ON
}
inst "lut" LUT4 at X1Y0.A {
  lut LUT O = I0 & I1 & I2 & I3
}
net "q" {
  route "ff" Q -> X0Y0 OUT -> "lut" I0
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
    assert f"{path}:4: " in result.stderr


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
        ("downhill", "A", "pip INT_X0Y0 A -> B\npip INT_X0Y0 A -> C  # hint\n"),
        ("uphill", "CLK_IN", "pip INT_X0Y0 LUT_OUT -> CLK_IN  # always\n"),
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
