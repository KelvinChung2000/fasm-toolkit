"""Output of the reference FASM grouping and merging functions."""

import pytest

from fasm_toolkit import compat as fasm
from fasm_toolkit import parse_string
from fasm_toolkit.compat.output import merge_and_sort


@pytest.mark.parametrize(
    ("text", "comment", "annotation", "blank"),
    [
        ("#", "", None, True),
        ("# text", " text", None, False),
        ('{ x = "v" }', False, True, False),
        ('{ x = "v" } # note', False, False, False),
        ("A # note", False, False, False),
    ],
)
def test_line_classification(
    text: str, comment: str | bool, annotation: bool | None, blank: bool
) -> None:
    (line,) = fasm.parse_fasm_string(text)
    assert fasm.output.is_only_comment(line) == comment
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
    ],
)
def test_merge_and_sort(source: str, expected: str) -> None:
    merged = merge_and_sort(model=iter(fasm.parse_fasm_string(source)))
    assert fasm.fasm_tuple_to_string(merged) == expected


def test_reference_comment_group_repetition_is_confined_to_compat() -> None:
    source = "# lead\nT.B\n# next\nT.A"
    merged = fasm.output.merge_and_sort(fasm.parse_fasm_string(source))
    expected = "# next\nT.A\n# lead\nT.B\n"
    assert fasm.fasm_tuple_to_string(merged) == expected + "# lead\nT.B\n"
    assert parse_string(source).merged().to_string() == expected


def test_tile_order_and_zero_feature_filter() -> None:
    lines = fasm.parse_fasm_string("T10.Z[3]\nT2.Y\nT10.Z[0]\nT3.DROP\nT2.DROP")
    merged = fasm.output.merge_and_sort(
        iter(lines),
        zero_function=lambda name: name.endswith(".DROP"),
        sort_key=lambda tile: int(tile[1:]),
    )
    assert (
        fasm.fasm_tuple_to_string(merged) == "T2.DROP\nT2.Y\n\nT10.Z[3:0] = 4'b1001\n"
    )


def test_merge_features_returns_binary_reference_tuple() -> None:
    lines = fasm.parse_fasm_string("A[1]\nA[4]")
    merged = fasm.output.merge_features([line.set_feature for line in lines])
    assert merged == fasm.SetFasmFeature("A", 0, 4, 18, fasm.ValueFormat.VERILOG_BINARY)


def test_contradictory_writes_raise_during_merge() -> None:
    lines = fasm.parse_fasm_string("A[1]\nA[1] = 0")
    with pytest.raises(AssertionError):
        fasm.output.merge_and_sort(lines)
