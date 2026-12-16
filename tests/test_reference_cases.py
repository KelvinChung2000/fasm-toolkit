"""Cases from ``tests/test_simple.py`` in chipsalliance/fasm."""

from conftest import example

from fasm_toolkit import (
    FasmFile,
    FasmLine,
    SetFasmFeature,
    parse_file,
    parse_string,
)


def check_round_trip(file: FasmFile) -> None:
    """Reference invariant: parsing the emitted text yields equal lines."""
    text = file.to_string()
    assert parse_string(text).lines == file.lines


def test_blank_file() -> None:
    result = parse_file(example("blank.fasm"))
    assert result.lines == ()
    check_round_trip(result)


def test_comment_file() -> None:
    result = parse_file(example("comment.fasm"))
    assert result.lines == (FasmLine(comment=" Only a comment."),)
    check_round_trip(result)


def test_one_line_feature() -> None:
    result = parse_file(example("feature_only.fasm"))
    assert result.lines == (
        FasmLine(set_feature=SetFasmFeature(feature="EXAMPLE_FEATURE.X0.Y0.BLAH")),
    )
    assert result.to_string() == "EXAMPLE_FEATURE.X0.Y0.BLAH\n"
    check_round_trip(result)


def test_examples_file() -> None:
    result = parse_file(example("many.fasm"))
    check_round_trip(result)
