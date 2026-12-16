"""Error handling for syntactic and semantic problems."""

import subprocess
import sys

import pytest
from conftest import example

from fasm_toolkit import FasmSyntaxError, FasmValidationError, parse_string


def test_syntax_error_on_missing_feature_name() -> None:
    with pytest.raises(FasmSyntaxError):
        parse_string("[1:0] = 1")


def test_syntax_error_on_invalid_character() -> None:
    with pytest.raises(FasmSyntaxError):
        parse_string("@nope")


def test_syntax_error_on_unclosed_address() -> None:
    with pytest.raises(FasmSyntaxError):
        parse_string("feat[1 = 1")


def test_value_does_not_fit_address_width() -> None:
    with pytest.raises(FasmValidationError):
        parse_string("a[0:0] = 2")


def test_plain_value_too_wide_for_implicit_width() -> None:
    with pytest.raises(FasmValidationError):
        parse_string("feat = 2")


def test_declared_width_exceeds_address_width() -> None:
    with pytest.raises(FasmValidationError):
        parse_string("a[3:0] = 8'hFF")


def test_value_does_not_fit_declared_width() -> None:
    with pytest.raises(FasmValidationError):
        parse_string("a[3:0] = 1'd2")


@pytest.mark.parametrize("text", ["a[0:3] = 1", "a[3:0] = " + "9" * 5000])
def test_unrepresentable_number_is_a_validation_error(text: str) -> None:
    with pytest.raises(FasmValidationError):
        parse_string(text)


@pytest.mark.parametrize("text", ["a..b", "a.b.", "a.0b", r'a { x = "C:\tmp" }'])
def test_malformed_token_is_a_syntax_error(text: str) -> None:
    with pytest.raises(FasmSyntaxError):
        parse_string(text)


def test_first_error_in_the_file_is_reported() -> None:
    with pytest.raises(FasmValidationError):
        parse_string("a = 2\na b\n")


@pytest.mark.parametrize("newline", ["\n", "\r\n"])
@pytest.mark.parametrize(
    ("invalid", "column"), [("E..F", 2), ("A[4:x] = 2", 5), ("A[4:0]=5'hZ", 11)]
)
def test_syntax_error_after_feature_run(
    newline: str, invalid: str, column: int
) -> None:
    text = newline.join(["A.B", "A.C", "", "A.D", invalid, "G"])
    with pytest.raises(FasmSyntaxError, match=rf"line 5, column {column}\b"):
        parse_string(text)


def test_parse_file_does_not_use_the_locale_encoding() -> None:
    snippet = (
        "import sys, warnings, fasm_toolkit\n"
        "warnings.simplefilter('error', EncodingWarning)\n"
        "fasm_toolkit.parse_file(sys.argv[1])"
    )
    path = str(example("many.fasm"))
    subprocess.run(
        [sys.executable, "-X", "warn_default_encoding", "-c", snippet, path], check=True
    )
