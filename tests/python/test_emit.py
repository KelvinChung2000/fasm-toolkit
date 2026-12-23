"""Writing lines back to FASM text."""

import pytest

from fasm_toolkit import (
    FasmFeature,
    FasmFile,
    FasmLine,
    ValueFormat,
    parse_string,
)


@pytest.mark.parametrize(
    ("text", "expected"),
    [
        pytest.param("feat", "feat\n", id="implicit-one"),
        pytest.param("feat = 1", "feat = 1\n", id="explicit-one"),
        pytest.param("a.INIT[17]", "a.INIT[17]\n", id="single-bit-address"),
        pytest.param("a[63:32] = 32'hFF", "a[63:32] = 32'hFF\n", id="range"),
        pytest.param("a[63:32] = 5'h1F", "a[63:32] = 32'h1F\n", id="address-width"),
    ],
)
def test_emitted_text(text: str, expected: str) -> None:
    assert parse_string(text).to_string() == expected


@pytest.mark.parametrize(
    ("fmt", "expected"),
    [
        (ValueFormat.VERILOG_HEX, "a[7:0] = 8'hFF\n"),
        (ValueFormat.VERILOG_BINARY, "a[7:0] = 8'b11111111\n"),
        (ValueFormat.VERILOG_OCTAL, "a[7:0] = 8'o377\n"),
        (ValueFormat.VERILOG_DECIMAL, "a[7:0] = 8'd255\n"),
    ],
)
def test_value_format_emission(fmt: ValueFormat, expected: str) -> None:
    file = FasmFile((FasmLine(FasmFeature("a", 0, 7, 255, fmt)),))
    assert file.to_string() == expected


def test_annotations_emission() -> None:
    file = parse_string('feat { a = "b", c = "d" }')
    assert file.to_string() == 'feat { a = "b", c = "d" }\n'


def test_comment_only_emission() -> None:
    assert parse_string("# hi").to_string() == "# hi\n"


def test_blank_file_emits_single_newline() -> None:
    assert FasmFile().to_string() == "\n"


def test_canonical_expands_and_sorts() -> None:
    text = "Z[1] = 1\nA[0] = 1\nA[3:0] = 4'b0100"
    assert parse_string(text).to_string(canonical=True) == "A\nA[2]\nZ[1]\n"


def test_canonical_drops_zero_values() -> None:
    assert parse_string("a[7:0] = 8'b0").to_string(canonical=True) == "\n"


@pytest.mark.parametrize(
    ("value", "expected"),
    [
        (0b1010, [FasmFeature("A", 1), FasmFeature("A", 3)]),
        (0b0001, [FasmFeature("A")]),
        (0, []),
    ],
)
def test_canonical_bits(value: int, expected: list[FasmFeature]) -> None:
    feature = FasmFeature(
        name="A",
        low=0,
        high=3,
        value=value,
        value_format=ValueFormat.VERILOG_BINARY,
    )
    assert list(feature.canonical_bits()) == expected


def test_canonicalize_file_dedupes_and_sorts() -> None:
    file = parse_string("B[1] = 1\nA\nA")
    canonical = file.canonical()
    assert canonical.to_string() == "A\nB[1]\n"
