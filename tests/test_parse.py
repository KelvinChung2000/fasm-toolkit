"""Parsing FASM text."""

import contextlib
import gc

import pytest
from conftest import example

from fasm_toolkit import (
    Address,
    Annotation,
    FasmError,
    FasmLine,
    SetFasmFeature,
    ValueFormat,
    parse_file,
    parse_string,
)


def test_blank_file_is_empty() -> None:
    assert parse_file(example("blank.fasm")).lines == ()


def test_blank_string_is_empty() -> None:
    assert parse_string("").lines == ()
    assert parse_string("\n\n\n").lines == ()


def test_comment_only_line_keeps_text_after_hash() -> None:
    file = parse_file(example("comment.fasm"))
    assert file.lines == (FasmLine(comment=" Only a comment."),)


def test_empty_comment() -> None:
    assert parse_string("#").lines == (FasmLine(comment=""),)


def test_comment_preserves_trailing_whitespace() -> None:
    assert parse_string("#   ").lines == (FasmLine(comment="   "),)


def test_implicit_one_feature() -> None:
    file = parse_file(example("feature_only.fasm"))
    assert file.lines == (
        FasmLine(set_feature=SetFasmFeature(feature="EXAMPLE_FEATURE.X0.Y0.BLAH")),
    )
    assert file.lines[0].set_feature.value_format is None


def test_explicit_one_differs_from_implicit_one() -> None:
    implicit = parse_string("feat").lines[0].set_feature
    explicit = parse_string("feat = 1").lines[0].set_feature
    assert (implicit.value, implicit.value_format) == (1, None)
    assert (explicit.value, explicit.value_format) == (1, ValueFormat.PLAIN)


@pytest.mark.parametrize("newline", ["\n", "\r\n"])
def test_feature_runs_preserve_line_boundaries(newline: str) -> None:
    names = [f"INT_X{i}.WIRE" for i in range(513)]
    text = newline.join(
        [*names, "", "\tA  ", "A", "# route  ", 'B[2] { x = "y" } # tail', "C"]
    )
    assert parse_string(text).lines == (
        *(FasmLine(SetFasmFeature(name)) for name in names),
        FasmLine(SetFasmFeature("A")),
        FasmLine(SetFasmFeature("A")),
        FasmLine(comment=" route  "),
        FasmLine(SetFasmFeature("B", 2), (Annotation("x", "y"),), " tail"),
        FasmLine(SetFasmFeature("C")),
    )


def test_single_bit_address() -> None:
    feature = parse_string("a.b.INIT[17]").lines[0].set_feature
    assert feature.address == Address(low=17, high=None)
    assert feature.address.width == 1


def test_range_address_high_low_order() -> None:
    feature = parse_string("a[63:32] = 32'h1").lines[0].set_feature
    assert feature.address == Address(low=32, high=63)
    assert feature.address.width == 32


@pytest.mark.parametrize(
    ("text", "expected_value", "expected_format"),
    [
        ("a[7:0] = 8'hFF", 255, ValueFormat.VERILOG_HEX),
        ("a[7:0] = 8'b1010", 10, ValueFormat.VERILOG_BINARY),
        ("a[7:0] = 8'd42", 42, ValueFormat.VERILOG_DECIMAL),
        ("a[7:0] = 8'o52", 42, ValueFormat.VERILOG_OCTAL),
        ("a[7:0] = 42", 42, ValueFormat.PLAIN),
    ],
)
def test_value_formats(
    text: str, expected_value: int, expected_format: ValueFormat
) -> None:
    feature = parse_string(text).lines[0].set_feature
    assert (feature.value, feature.value_format) == (expected_value, expected_format)


def test_unsized_value() -> None:
    feature = parse_string("a[7:0] = 'hFF").lines[0].set_feature
    assert (feature.value, feature.value_format) == (255, ValueFormat.VERILOG_HEX)


def test_underscores_in_values_are_ignored() -> None:
    feature = parse_string("a[31:0] = 32'b1111_0000_1111_0000").lines[0].set_feature
    assert feature.value == 0xF0F0


def test_annotations() -> None:
    line = parse_string('feat { module = "top", file = "/a/b.txt" }').lines[0]
    assert line.set_feature.feature == "feat"
    assert line.annotations == (
        Annotation("module", "top"),
        Annotation("file", "/a/b.txt"),
    )


def test_empty_annotation_value() -> None:
    line = parse_string('feat { .attr = "" }').lines[0]
    assert line.annotations == (Annotation(".attr", ""),)


def test_annotation_only_line() -> None:
    line = parse_string('{ .top_module = "/a/b/c/d.txt" }').lines[0]
    assert line.set_feature is None
    assert line.annotations == (Annotation(".top_module", "/a/b/c/d.txt"),)


def test_feature_annotation_and_comment_on_one_line() -> None:
    line = parse_string('feat { a = "b" } # trailing').lines[0]
    assert line.set_feature.feature == "feat"
    assert line.annotations == (Annotation("a", "b"),)
    assert line.comment == " trailing"


def test_zero_value_is_kept() -> None:
    feature = parse_string("a[0:0] = 1'b0").lines[0].set_feature
    assert (feature.value, feature.value_format) == (0, ValueFormat.VERILOG_BINARY)


def test_many_example_parses_without_error() -> None:
    file = parse_file(example("many.fasm"))
    assert len(file.lines) > 0


@pytest.mark.parametrize("enabled", [True, False])
@pytest.mark.parametrize("text", ["A.B\n", "A..B\n", "A[0] = 2\n"])
def test_parse_restores_the_garbage_collector(text: str, enabled: bool) -> None:
    was_enabled = gc.isenabled()
    (gc.enable if enabled else gc.disable)()
    try:
        with contextlib.suppress(FasmError):
            parse_string(text)
        assert gc.isenabled() is enabled
    finally:
        (gc.enable if was_enabled else gc.disable)()


def test_parse_defers_garbage_collection() -> None:
    phases: list[str] = []

    def record(phase: str, _info: dict[str, int]) -> None:
        phases.append(phase)

    gc.callbacks.append(record)
    try:
        parse_string("A.B[1:0] = 2'b11\n" * 5000)
    finally:
        gc.callbacks.remove(record)
    assert phases.count("start") <= 1
