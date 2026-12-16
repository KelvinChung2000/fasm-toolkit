"""Parse FASM text with a Lark grammar."""

from collections.abc import Iterable
from importlib import resources
from itertools import chain
from pathlib import Path
from typing import NamedTuple, cast

from lark import Lark, Token, Transformer, v_args
from lark.exceptions import LarkError
from loguru import logger

from fasm_toolkit.errors import FasmSyntaxError, FasmValidationError
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import (
    Address,
    Annotation,
    FasmLine,
    SetFasmFeature,
    ValueFormat,
)

__all__ = [
    "parse_fasm_filename",
    "parse_fasm_string",
    "parse_file",
    "parse_string",
]


class _ParsedValue(NamedTuple):
    value: int
    value_format: ValueFormat
    declared_width: int | None


def _digits(token: object) -> str:
    return str(token).replace("_", "")


def _simple_line(text: str) -> FasmLine:
    if text[0] == "#":
        return FasmLine(comment=text[1:])
    return FasmLine(SetFasmFeature(text))


class _ToLines(Transformer):
    def start(self, groups: list[Iterable[FasmLine]]) -> list[FasmLine]:
        return list(chain.from_iterable(groups))

    def simple_lines(self, items: list[Token]) -> list[FasmLine]:
        block = items[0]
        if "#" not in block:
            return [FasmLine(SetFasmFeature(name)) for name in block.split()]
        lines = (raw.removesuffix("\r") for raw in block.split("\n"))
        return [_simple_line(text) for text in lines if text]

    @v_args(inline=True)
    def fasm_line(
        self,
        set_feature: SetFasmFeature | None,
        annotations: tuple[Annotation, ...] | None,
        comment: Token | None,
    ) -> list[FasmLine]:
        text = None if comment is None else str(comment)[1:]
        line = FasmLine(set_feature, annotations, text)
        return [] if line.is_blank else [line]

    @v_args(inline=True)
    def set_feature(
        self, name: Token, address: Address | None, parsed: _ParsedValue | None
    ) -> SetFasmFeature:
        feature = SetFasmFeature(str(name)).with_address(address)
        if parsed is None:
            return feature
        value, value_format, declared = parsed
        feature = feature._replace(value=value, value_format=value_format)
        width = feature.checked_width()
        if declared is not None and declared > width:
            raise FasmValidationError(
                f"declared width {declared} exceeds address width {width} "
                f"for feature {name}"
            )
        if declared and value.bit_length() > declared:
            raise FasmValidationError(
                f"value {value} does not fit in declared width {declared} "
                f"for feature {name}"
            )
        return feature

    @v_args(inline=True)
    def address(self, first: Token, second: Token | None) -> Address:
        # Written [high:low]; for a single index [n] the grammar leaves the
        # second slot empty.
        if second is None:
            return Address(low=int(first), high=None)
        return Address(low=int(second), high=int(first))

    def annotations(self, items: list[Annotation]) -> tuple[Annotation, ...]:
        return tuple(items)

    @v_args(inline=True)
    def annotation(self, name: Token, value: Token) -> Annotation:
        return Annotation(str(name), str(value)[1:-1])

    def _sized(
        self, items: list[Token], base: int, value_format: ValueFormat
    ) -> _ParsedValue:
        declared_width = int(items[0]) if len(items) == 2 else None
        return _ParsedValue(int(_digits(items[-1]), base), value_format, declared_width)

    def hex_value(self, items: list[Token]) -> _ParsedValue:
        return self._sized(items, 16, ValueFormat.VERILOG_HEX)

    def bin_value(self, items: list[Token]) -> _ParsedValue:
        return self._sized(items, 2, ValueFormat.VERILOG_BINARY)

    def dec_value(self, items: list[Token]) -> _ParsedValue:
        return self._sized(items, 10, ValueFormat.VERILOG_DECIMAL)

    def oct_value(self, items: list[Token]) -> _ParsedValue:
        return self._sized(items, 8, ValueFormat.VERILOG_OCTAL)

    def plain_value(self, items: list[Token]) -> _ParsedValue:
        return _ParsedValue(int(_digits(items[0])), ValueFormat.PLAIN, None)


def _build_parser() -> Lark:
    grammar = (
        resources.files("fasm_toolkit.grammar")
        .joinpath("fasm.lark")
        .read_text(encoding="utf-8")
    )
    return Lark(
        grammar,
        start=["start", "line"],
        parser="lalr",
        lexer="contextual",
        maybe_placeholders=True,
        propagate_positions=False,
        transformer=_ToLines(),
    )


_PARSER = _build_parser()


def parse_fasm_string(s: str) -> FasmFile:
    """Parse FASM text. Raises FasmSyntaxError or FasmValidationError.

    >>> parse_fasm_string("a.b.c = 1")[0].set_feature.feature
    'a.b.c'
    """
    rule = "start" if "\n" in s else "line"
    text = s if s.endswith("\n") else s + "\n"
    try:
        lines = cast("list[FasmLine]", _PARSER.parse(text, start=rule))
    except LarkError as exc:
        logger.debug("FASM syntax error: {}", exc)
        raise FasmSyntaxError(f"Parse error - {exc}") from exc
    except (FasmValidationError, ValueError) as exc:
        logger.debug("FASM validation error: {}", exc)
        raise FasmValidationError(f"Parse error - {exc}") from exc
    logger.debug("Parsed {} FASM line(s) from {} characters", len(lines), len(text))
    return FasmFile(tuple(lines))


def parse_fasm_filename(filename: str | Path) -> FasmFile:
    """Parse a UTF-8 FASM file. Raises as :func:`parse_fasm_string` does."""
    logger.debug("Reading FASM file: {}", filename)
    return parse_fasm_string(Path(filename).read_text(encoding="utf-8"))


parse_string = parse_fasm_string
parse_file = parse_fasm_filename
