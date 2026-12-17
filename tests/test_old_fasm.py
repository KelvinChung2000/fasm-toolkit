"""The ``fasm`` package interface in ``fasm_toolkit.old_fasm``."""

from pathlib import Path

import pytest
from conftest import EXAMPLES, example

import fasm_toolkit.old_fasm as fasm
from fasm_toolkit import FasmError, FasmValidationError, parse_file

BINARY = fasm.ValueFormat.VERILOG_BINARY
DECIMAL = fasm.ValueFormat.VERILOG_DECIMAL
HEX = fasm.ValueFormat.VERILOG_HEX
OCTAL = fasm.ValueFormat.VERILOG_OCTAL
PLAIN = fasm.ValueFormat.PLAIN


@pytest.mark.parametrize("code", range(5))
def test_reference_format_codes(code: int) -> None:
    assert fasm.ValueFormat(code) is (PLAIN, DECIMAL, HEX, BINARY, OCTAL)[code]


@pytest.mark.parametrize(
    ("text", "set_feature", "annotations", "comment"),
    [
        ("a.b", ("a.b", None, None, 1, None), None, None),
        ("a.b = 0", ("a.b", None, None, 0, PLAIN), None, None),
        ("a[4]", ("a", 4, None, 1, None), None, None),
        ("a[7:4] = 4'b1010", ("a", 4, 7, 10, BINARY), None, None),
        ("a[3:0] = 4'b_1_0", ("a", 0, 3, 2, BINARY), None, None),
        ("a[3:0] = 'h_A", ("a", 0, 3, 10, HEX), None, None),
        ("a[3:0] = 'd_9", ("a", 0, 3, 9, DECIMAL), None, None),
        ("a[3:0] = 'o_7", ("a", 0, 3, 7, OCTAL), None, None),
        ("a = 0'd1", ("a", None, None, 1, DECIMAL), None, None),
        ("a[7:0] = 8'hF0 # c", ("a", 0, 7, 240, HEX), None, " c"),
        ('{ x = "y", .z = "" }', None, (("x", "y"), (".z", "")), None),
        (r'{ x = "q\"\\z" }', None, (("x", r"q\"\\z"),), None),
        ("#", None, None, ""),
    ],
)
def test_parse_returns_reference_tuples(
    text: str,
    set_feature: tuple[str, int | None, int | None, int, fasm.ValueFormat | None]
    | None,
    annotations: tuple[tuple[str, str], ...] | None,
    comment: str | None,
) -> None:
    assert list(fasm.parse_fasm_string(text)) == [(set_feature, annotations, comment)]


def test_reference_field_names() -> None:
    (line,) = fasm.parse_fasm_string('a[7:4] = 4\'b1010 { x = "y" }')
    assert line.set_feature is not None
    assert line.annotations is not None
    assert line.set_feature.feature == "a"
    assert (line.set_feature.start, line.set_feature.end) == (4, 7)
    assert line.set_feature.value_format is BINARY
    assert line.annotations[0].name == "x"


@pytest.mark.parametrize("newline", ["\n", "\r\n"])
def test_mixed_lines_keep_reference_types_and_text(newline: str) -> None:
    text = newline.join(["A.B", "# π\u2028x  ", "", "A.B", "#", "C[0]", "D"])
    model = fasm.parse_fasm_string(text)
    assert all(isinstance(line, fasm.FasmLine) for line in model)
    assert isinstance(model[0].set_feature, fasm.SetFasmFeature)
    assert fasm.fasm_tuple_to_string(model) == "A.B\n# π\u2028x  \nA.B\n#\nC[0]\nD\n"


@pytest.mark.parametrize(
    ("text", "width", "value", "expected"),
    [
        ("A", 1, None, "A"),
        ("A[7:4] = 'h0a", 4, "4'hA", "A[7:4] = 4'hA"),
        ("A[1] = 0", 1, "0", "A[1] = 0"),
    ],
)
def test_feature_output_helpers(
    text: str, width: int, value: str | None, expected: str
) -> None:
    feature = fasm.parse_fasm_string(text)[0].set_feature
    assert feature is not None
    assert fasm.set_feature_width(set_feature=feature) == width
    assert fasm.set_feature_to_str(set_feature=feature) == expected
    if value is not None:
        assert feature.value_format is not None
        assert (
            fasm.fasm_value_to_str(
                value=feature.value, width=width, value_format=feature.value_format
            )
            == value
        )


@pytest.mark.parametrize("text", ["A[0]", "A[1:1]", "A = 1"])
def test_canonical_format_check_rejects_noncanonical_features(text: str) -> None:
    feature = fasm.parse_fasm_string(text)[0].set_feature
    assert feature is not None
    with pytest.raises(FasmValidationError):
        fasm.set_feature_to_str(feature, check_if_canonical=True)


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        ("a", [("a", None)]),
        ("a = 0", []),
        ("a[0]", [("a", None)]),
        ("a[5]", [("a", 5)]),
        ("a[7:4] = 4'b1010", [("a", 5), ("a", 7)]),
        ("a[1:0] = 2'b11", [("a", None), ("a", 1)]),
        ("a[3:0] = 0", []),
    ],
)
def test_canonical_features(text: str, expected: list[tuple[str, int | None]]) -> None:
    (line,) = fasm.parse_fasm_string(text)
    assert line.set_feature is not None
    assert list(fasm.canonical_features(line.set_feature)) == [
        (feature, start, None, 1, None) for feature, start in expected
    ]


@pytest.mark.parametrize(
    ("canonical", "expected"),
    [
        (False, [r"""a[3:0] = 4'hA { x = "q\"" } # c"""]),
        (True, ["a[1]", "a[3]"]),
    ],
)
def test_line_to_string_yields_strings(canonical: bool, expected: list[str]) -> None:
    (line,) = fasm.parse_fasm_string(r"""a[3:0]=4'hA {x="q\""} # c""")
    assert list(fasm.fasm_line_to_string(line, canonical=canonical)) == expected


@pytest.mark.parametrize("canonical", [False, True])
@pytest.mark.parametrize("name", EXAMPLES)
def test_tuple_to_string_accepts_lists_and_iterators(
    name: str, canonical: bool
) -> None:
    model = fasm.parse_fasm_filename(str(example(name)))
    expected = parse_file(example(name)).to_string(canonical=canonical)
    assert fasm.fasm_tuple_to_string(model, canonical=canonical) == expected
    assert fasm.fasm_tuple_to_string(iter(model), canonical=canonical) == expected


@pytest.mark.parametrize("text", ["a b", "a = 2", "a[0:3] = 1"])
def test_rejected_input_reports_a_parse_error(tmp_path: Path, text: str) -> None:
    path = tmp_path / "bad.fasm"
    path.write_text(text, encoding="utf-8")
    with pytest.raises(FasmError, match=r"^Parse error"):
        fasm.parse_fasm_string(text)
    with pytest.raises(FasmError, match=r"^Parse error"):
        fasm.parse_fasm_filename(str(path))


@pytest.mark.parametrize("text", ["a = 2", "a[0:0] = 2", "a[3:0] = 8'hFF"])
def test_value_that_does_not_fit_is_a_value_error(text: str) -> None:
    with pytest.raises(ValueError, match=r"^Parse error"):
        fasm.parse_fasm_string(text)


def test_overflowing_tuple_is_rejected() -> None:
    feature = fasm.SetFasmFeature("a", 0, 1, 4, BINARY)
    with pytest.raises(FasmValidationError):
        list(fasm.canonical_features(feature))
    with pytest.raises(FasmValidationError):
        list(fasm.fasm_line_to_string(fasm.FasmLine(feature, None, None)))
