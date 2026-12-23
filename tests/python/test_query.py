"""The editing facade (edit / Editor / Selection)."""

from collections.abc import Callable

import pytest

from fasm_toolkit import (
    FasmBuilder,
    FasmFile,
    FasmLine,
    Selection,
    bits,
    edit,
    parse_string,
)
from fasm_toolkit.errors import FasmBuildError

SOURCE = (
    "# header comment\n"
    "TILE_X0Y0.LUT.INIT[15:0] = 16'hABCD\n"
    "TILE_X0Y0.MUX.SEL0\n"
    "TILE_X1Y0.LUT.INIT[15:0] = 16'h1234\n"
    'TILE_X1Y0.MUX.SEL0 { net = "clk" }\n'
)


def _file() -> FasmFile:
    return parse_string(SOURCE)


def test_edit_without_changes_preserves_file() -> None:
    file = _file()
    assert edit(file).commit() == file


def test_select_by_prefix_matches_only_those_lines() -> None:
    sel = edit(_file()).select(prefix="TILE_X0Y0.LUT")
    assert len(sel) == 1
    assert next(iter(sel)).feature.name == "TILE_X0Y0.LUT.INIT"


def test_select_by_prefix_ignores_longer_name_parts() -> None:
    assert len(edit(_file()).select(prefix="TILE_X0")) == 0


def test_select_by_name_is_exact() -> None:
    sel = edit(_file()).select(name="TILE_X0Y0.MUX.SEL0")
    assert len(sel) == 1


def test_select_by_predicate() -> None:
    sel = edit(_file()).select(predicate=lambda line: line.comment is not None)
    assert len(sel) == 1
    assert next(iter(sel)).comment == " header comment"


def test_select_by_annotation() -> None:
    sel = edit(_file()).select(has_annotation="net")
    assert len(sel) == 1
    assert next(iter(sel)).feature.name == "TILE_X1Y0.MUX.SEL0"


def test_set_value_changes_only_selected_and_keeps_format() -> None:
    out = edit(_file()).select(prefix="TILE_X0Y0.LUT").set_value(0).commit()
    lines = out.to_string().splitlines()
    assert lines[1] == "TILE_X0Y0.LUT.INIT[15:0] = 16'h0"
    assert lines[3] == "TILE_X1Y0.LUT.INIT[15:0] = 16'h1234"


def test_untouched_lines_are_byte_identical() -> None:
    out = (
        edit(_file())
        .select(name="TILE_X0Y0.MUX.SEL0")
        .add_annotation("note", "x")
        .commit()
    )
    out_lines = out.to_string().splitlines()
    src_lines = SOURCE.splitlines()
    for i in (0, 1, 3, 4):
        assert out_lines[i] == src_lines[i]


def test_set_address_revalidates_width() -> None:
    src = parse_string("F[15:0] = 16'hFFFF\n")
    with pytest.raises(FasmBuildError, match="does not fit"):
        edit(src).select(name="F").set_address(bits(3, 0))


def test_rename_adds_prefix() -> None:
    out = (
        edit(_file()).select(prefix="TILE_X0Y0").rename(lambda n: "BLOCK." + n).commit()
    )
    names = [line.feature.name for line in out.feature_lines()]
    assert "BLOCK.TILE_X0Y0.LUT.INIT" in names
    assert "TILE_X1Y0.LUT.INIT" in names


def test_rename_validates_result() -> None:
    with pytest.raises(FasmBuildError, match="invalid feature name"):
        edit(_file()).select(prefix="TILE_X0Y0.LUT").rename(lambda n: "0" + n)


def test_remove_drops_selected_lines() -> None:
    out = edit(_file()).select(prefix="TILE_X1Y0").remove().commit()
    names = [line.feature.name for line in out.feature_lines()]
    assert all(not n.startswith("TILE_X1Y0") for n in names)
    assert len(out) == 3


def test_map_applies_arbitrary_transform() -> None:
    out = (
        edit(_file())
        .select(prefix="TILE_X0Y0.MUX")
        .map(lambda line: line._replace(comment=" mapped"))
        .commit()
    )
    line = next(
        ln for ln in out if ln.feature and ln.feature.name == "TILE_X0Y0.MUX.SEL0"
    )
    assert line.comment == " mapped"


def test_insert_after_selection() -> None:
    extra = FasmBuilder().enable("TILE_X0Y0.EXTRA").build()
    editor = edit(_file())
    out = editor.insert_after(editor.select(name="TILE_X0Y0.MUX.SEL0"), extra).commit()
    names = [line.feature.name for line in out.feature_lines()]
    assert names.index("TILE_X0Y0.EXTRA") == names.index("TILE_X0Y0.MUX.SEL0") + 1


def test_insert_before_selection() -> None:
    extra = (FasmLine(comment=" section: tile 1"),)
    editor = edit(_file())
    out = editor.insert_before(editor.select(name="TILE_X1Y0.LUT.INIT"), extra).commit()
    text = out.to_string()
    assert "# section: tile 1\nTILE_X1Y0.LUT.INIT" in text


def test_append_adds_to_end() -> None:
    out = edit(_file()).append((FasmLine(comment=" end"),)).commit()
    assert out[-1].comment == " end"


def test_chained_edits_read_top_to_bottom() -> None:
    out = (
        edit(_file())
        .select(prefix="TILE_X0Y0.LUT")
        .set_value(0)
        .select(prefix="TILE_X1Y0.LUT")
        .set_value(1)
        .commit()
    )
    text = out.to_string()
    assert "TILE_X0Y0.LUT.INIT[15:0] = 16'h0" in text
    assert "TILE_X1Y0.LUT.INIT[15:0] = 16'h1" in text


def test_editor_is_immutable() -> None:
    file = _file()
    editor = edit(file)
    editor.select(prefix="TILE_X0Y0.LUT").set_value(0)
    assert editor.commit() == file


def test_insert_before_empty_selection_raises() -> None:
    editor = edit(_file())
    empty = editor.select(name="does.not.exist")
    with pytest.raises(FasmBuildError, match="empty"):
        editor.insert_before(empty, (FasmLine(comment=" x"),))


@pytest.mark.parametrize(
    ("text", "value"), [('a"b', r"a\"b"), ("C:\\tmp", r"C:\\tmp"), ('q"', r"q\"")]
)
def test_added_annotation_is_escaped_and_round_trips(text: str, value: str) -> None:
    editor = edit(parse_string("X.Y\n"))
    out = editor.select(name="X.Y").add_annotation("net", text).commit()
    assert out[0].annotations[0].text == text
    assert out.to_string() == f'X.Y {{ net = "{value}" }}\n'
    assert parse_string(out.to_string()) == out


@pytest.mark.parametrize(
    ("change", "message"),
    [
        (lambda s: s.add_annotation("bad name", "v"), "invalid annotation name"),
        (lambda s: s.add_annotation("net", "a\nb"), "newline"),
        (lambda s: s.set_value(-1), "negative"),
        (lambda s: s.map(lambda _line: "nope"), "must return a FasmLine"),
        (lambda s: s.editor.append(["not a line"]), "expected FasmLine"),
        (lambda s: s.editor.select().set_value(0), "requires a feature line"),
        (lambda s: s.editor.select().set_value(0), "header"),
    ],
)
def test_invalid_change_raises(
    change: Callable[[Selection], object], message: str
) -> None:
    with pytest.raises(FasmBuildError, match=message):
        change(edit(_file()).select(name="TILE_X0Y0.LUT.INIT"))


def test_selection_insert_after_is_chainable() -> None:
    extra = FasmBuilder().enable("TILE_X0Y0.EXTRA").build()
    out = edit(_file()).select(name="TILE_X0Y0.MUX.SEL0").insert_after(extra).commit()
    names = [line.feature.name for line in out.feature_lines()]
    assert names.index("TILE_X0Y0.EXTRA") == names.index("TILE_X0Y0.MUX.SEL0") + 1


def test_selection_insert_before_is_chainable() -> None:
    out = (
        edit(_file())
        .select(name="TILE_X1Y0.LUT.INIT")
        .insert_before(FasmLine(comment=" section"))
        .commit()
    )
    assert "# section\nTILE_X1Y0.LUT.INIT" in out.to_string()


def test_insert_with_foreign_selection_raises() -> None:
    a = edit(parse_string("A\n"))
    b = edit(parse_string("B\n"))
    with pytest.raises(FasmBuildError, match="different editor"):
        a.insert_before(b.select(name="B"), (FasmLine(comment=" x"),))


def test_insert_with_stale_selection_raises() -> None:
    ed = edit(parse_string("A.X\nB.Y\n"))
    stale = ed.select(name="A.X")
    ed2 = stale.remove()
    with pytest.raises(FasmBuildError, match="different editor"):
        ed2.insert_after(stale, (FasmLine(comment=" x"),))


def test_append_accepts_single_line() -> None:
    out = edit(parse_string("A\n")).append(FasmLine(comment=" end")).commit()
    assert out[-1].comment == " end"


def test_insert_after_accepts_single_line() -> None:
    out = (
        edit(parse_string("A\n"))
        .select(name="A")
        .insert_after(FasmLine(comment=" x"))
        .commit()
    )
    assert out[1].comment == " x"
