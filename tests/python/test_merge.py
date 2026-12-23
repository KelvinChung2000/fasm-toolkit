"""Grouping, merging and sorting of FASM lines."""

import pytest

import fasm_toolkit.old_fasm as fasm
from fasm_toolkit import (
    FasmError,
    FasmFeature,
    FasmFile,
    FasmLine,
    FasmMergeError,
    ValueFormat,
    merge_features,
    parse_string,
)


@pytest.mark.parametrize(
    ("text", "comment", "annotation", "blank"),
    [
        ("#", False, False, True),
        ("# text", True, False, False),
        ('{ x = "v" }', False, True, False),
        ('{ x = "v" } # note', False, False, False),
        ("A # note", False, False, False),
    ],
)
def test_line_classification(
    text: str, comment: bool, annotation: bool, blank: bool
) -> None:
    (line,) = fasm.parse_fasm_string(text)
    assert fasm.output.is_only_comment(line) is comment
    assert fasm.output.is_only_annotation(line) is annotation
    assert fasm.output.is_blank_line(line) is blank


@pytest.mark.parametrize(
    ("source", "expected"),
    [
        ("", "\n"),
        ("B.x[1]\nA.y\nB.x[0]", "A.y\n\nB.x[1:0] = 2'b11\n"),
        ("B.x[1]\nB.x[2] # note\nA.F", "A.F\n\nB.x[2] # note\nB.x[1]\n"),
        ('B\n{ x = "q\\\\" }\nA', 'A\n\nB\n\n{ x = "q\\\\" }\n'),
        ("A[1] #\nA[0]\n#", "A[1:0] = 2'b11\n"),
        ('{ x = "v" } #\nA', 'A\n\n{ x = "v" } #\n'),
        ("# lead\nA #", "# lead\nA #\n"),
        ("# only", "# only\n"),
        ("B.x[0] #\nC", "B.x[0]\n\nC\n"),
    ],
)
def test_merge_and_sort(source: str, expected: str) -> None:
    merged = list(
        fasm.output.merge_and_sort(model=iter(fasm.parse_fasm_string(source)))
    )
    assert fasm.fasm_tuple_to_string(merged) == expected
    assert all(isinstance(line, fasm.FasmLine) for line in merged)
    assert all(
        isinstance(line.set_feature, fasm.SetFasmFeature)
        for line in merged
        if line.set_feature
    )
    new_merged = parse_string(source).merged()
    assert new_merged.to_string() == expected
    assert all(isinstance(line, FasmLine) for line in new_merged)
    assert all(isinstance(feature, FasmFeature) for feature in new_merged.features())


def test_merged_file_keeps_each_comment_group_once() -> None:
    source = "# lead\nT.B\n# next\nT.A"
    merged = fasm.output.merge_and_sort(fasm.parse_fasm_string(source))
    expected = "# next\nT.A\n# lead\nT.B\n"
    assert fasm.fasm_tuple_to_string(merged) == expected + "# lead\nT.B\n"
    assert parse_string(source).merged().to_string() == expected


def test_tile_order_and_zero_feature_filter() -> None:
    source = "T10.Z[3]\nT2.Y\nT10.Z[0]\nT3.DROP\nT2.DROP"
    expected = "T2.DROP\nT2.Y\n\nT10.Z[3:0] = 4'b1001\n"

    def is_zero(name: str) -> bool:
        return name.endswith(".DROP")

    def tile_number(tile: str) -> int:
        return int(tile[1:])

    merged = fasm.output.merge_and_sort(
        iter(fasm.parse_fasm_string(source)),
        zero_function=is_zero,
        sort_key=tile_number,
    )
    assert fasm.fasm_tuple_to_string(merged) == expected
    file = parse_string(source).merged(is_zero_feature=is_zero, sort_key=tile_number)
    assert file.to_string() == expected


def test_merge_features_returns_binary_reference_tuple() -> None:
    lines = fasm.parse_fasm_string("A[1]\nA[4]")
    merged = fasm.output.merge_features([line.set_feature for line in lines])
    assert merged == fasm.SetFasmFeature("A", 0, 4, 18, fasm.ValueFormat.VERILOG_BINARY)


def test_contradictory_writes_raise_during_merge() -> None:
    lines = fasm.parse_fasm_string("A[1]\nA[1] = 0")
    with pytest.raises(FasmMergeError):
        fasm.output.merge_and_sort(lines)


@pytest.mark.parametrize(
    ("features", "expected"),
    [
        ("A[0]\nA[1]", "A[1:0] = 2'b11\n"),
        ("A[5]\nA[7]", "A[7:0] = 8'b10100000\n"),
    ],
)
def test_merge_features_packs_bits(features: str, expected: str) -> None:
    merged = merge_features(parse_string(features).features())
    assert merged.value_format is ValueFormat.VERILOG_BINARY
    assert FasmFile((FasmLine(merged),)).to_string() == expected


@pytest.mark.parametrize("features", ["A[0]\nB[1]", "A\nB"])
def test_merge_features_rejects_mixed_names(features: str) -> None:
    with pytest.raises(FasmMergeError, match="one feature name"):
        merge_features(parse_string(features).features())


def test_merged_rejects_contradictory_bits() -> None:
    with pytest.raises(FasmMergeError) as exc_info:
        parse_string("A[0] = 1\nA[0] = 0").merged()
    assert isinstance(exc_info.value, FasmError)


def test_merge_and_sort_merges_and_orders_groups() -> None:
    file = parse_string("B.x[1] = 1\nA.y\nB.x[0] = 1")
    result = file.merged()
    assert result.to_string() == "A.y\n\nB.x[1:0] = 2'b11\n"


def test_merge_and_sort_discards_blank_lines() -> None:
    file = parse_string("A.y\n\n\nA.z")
    result = file.merged()
    assert "\n\n" not in result.to_string().strip("\n")


def test_merge_and_sort_zero_function_drops_zero_tiles() -> None:
    file = parse_string("TILE_A.x = 0\nTILE_B.y")
    result = file.merged(is_zero_feature=lambda name: name.startswith("TILE_A"))
    text = result.to_string()
    assert "TILE_A" not in text
    assert "TILE_B.y" in text
