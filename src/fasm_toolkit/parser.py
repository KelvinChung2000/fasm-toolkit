"""Parse FASM with Lark and build native or reference-compatible lines."""

from collections.abc import Iterable, Sequence
from dataclasses import dataclass
from importlib import resources
from itertools import chain
from pathlib import Path
from typing import cast

from lark import Lark, Token, Transformer, v_args
from lark.exceptions import LarkError
from loguru import logger

from fasm_toolkit.errors import FasmError, FasmSyntaxError, FasmValidationError
from fasm_toolkit.ir import (
    Address,
    Annotation,
    FasmFile,
    FasmLine,
    FeatureValue,
    SetFeature,
    ValueFormat,
)

__all__ = [
    "parse_string",
    "parse_file",
    "FasmError",
    "FasmSyntaxError",
    "FasmValidationError",
]


@dataclass(frozen=True, slots=True)
class _ParsedValue:
    """Pairs a value with its declared literal width, for validation only."""

    value: FeatureValue
    declared_width: int | None


def _digits(token: object) -> str:
    return str(token).replace("_", "")


def _unescape_annotation_value(raw: str) -> str:
    out: list[str] = []
    i = 0
    while i < len(raw):
        if raw[i] == "\\" and i + 1 < len(raw):
            out.append(raw[i + 1])
            i += 2
        else:
            out.append(raw[i])
            i += 1
    return "".join(out)


class _ToIR(Transformer):
    def start(self, groups: list[Iterable[str | FasmLine]]) -> list[str | FasmLine]:
        return list(chain.from_iterable(groups))

    def simple_lines(self, items: list[Token]) -> Sequence[str | FasmLine]:
        block = items[0]
        if "#" not in block:
            return block.split()
        lines: list[str | FasmLine] = []
        for raw in block.split("\n"):
            text = raw.removesuffix("\r")
            if text:
                lines.append(FasmLine(comment=text[1:]) if text[0] == "#" else text)
        return lines

    @v_args(inline=True)
    def fasm_line(
        self,
        feature: SetFeature | None,
        annotations: tuple[Annotation, ...] | None,
        comment: object | None,
    ) -> list[FasmLine]:
        comment_text = None if comment is None else str(comment)[1:]
        anns = annotations if annotations is not None else ()
        if feature is None and not anns and comment_text is None:
            return []
        return [FasmLine(feature=feature, annotations=anns, comment=comment_text)]

    @v_args(inline=True)
    def set_feature(
        self,
        feature: object,
        address: Address | None,
        parsed: _ParsedValue | None,
    ) -> SetFeature:
        value: FeatureValue | None = None
        if parsed is not None:
            value = parsed.value
            width = address.width if address is not None else 1
            declared = parsed.declared_width
            if declared is not None and declared > width:
                raise FasmValidationError(
                    f"declared width {declared} exceeds address "
                    f"width {width} for feature {feature!s}"
                )
            if declared and value.value >= 1 << declared:
                raise FasmValidationError(
                    f"value {value.value} does not fit in declared width {declared} "
                    f"for feature {feature!s}"
                )
        result = SetFeature(name=str(feature), address=address, value=value)
        if value is not None and not result.value_fits():
            raise FasmValidationError(
                f"value {value.value} does not fit in width {result.width} "
                f"for feature {feature!s}"
            )
        return result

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
    def annotation(self, name: object, value: object) -> Annotation:
        return Annotation(
            name=str(name), value=_unescape_annotation_value(str(value)[1:-1])
        )

    # -- value alternatives ----------------------------------------------

    def _sized(self, items: list, base: int, fmt: ValueFormat) -> _ParsedValue:
        declared_width = int(str(items[0])) if len(items) == 2 else None
        return _ParsedValue(
            FeatureValue(int(_digits(items[-1]), base), fmt), declared_width
        )

    def hex_value(self, items: list) -> _ParsedValue:
        return self._sized(items, 16, ValueFormat.VERILOG_HEX)

    def bin_value(self, items: list) -> _ParsedValue:
        return self._sized(items, 2, ValueFormat.VERILOG_BINARY)

    def dec_value(self, items: list) -> _ParsedValue:
        return self._sized(items, 10, ValueFormat.VERILOG_DECIMAL)

    def oct_value(self, items: list) -> _ParsedValue:
        return self._sized(items, 8, ValueFormat.VERILOG_OCTAL)

    def plain_value(self, items: list) -> _ParsedValue:
        return _ParsedValue(
            FeatureValue(int(_digits(items[0]), 10), ValueFormat.PLAIN), None
        )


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
        transformer=_ToIR(),
    )


_PARSER = _build_parser()


def _parse_lines(text: str) -> list[str | FasmLine]:
    rule = "line" if "\n" not in text else "start"
    if not text.endswith("\n"):
        text = text + "\n"
    try:
        result = cast("list[str | FasmLine]", _PARSER.parse(text, start=rule))
    except LarkError as exc:
        logger.debug("FASM syntax error: {}", exc)
        raise FasmSyntaxError(str(exc)) from exc
    except FasmValidationError as exc:
        logger.debug("FASM validation error: {}", exc)
        raise
    except ValueError as exc:
        logger.debug("FASM validation error: {}", exc)
        raise FasmValidationError(str(exc)) from exc
    assert isinstance(result, list)
    logger.debug("Parsed {} FASM line(s) from {} characters", len(result), len(text))
    return result


def _read_file(path: str | Path) -> str:
    path = Path(path)
    logger.debug("Reading FASM file: {}", path)
    return path.read_text(encoding="utf-8")


def parse_string(text: str) -> FasmFile:
    """Parse a string of FASM source into a :class:`FasmFile`.

    >>> parse_string("a.b.c = 1").lines[0].feature.name
    'a.b.c'
    """
    return FasmFile(
        tuple(
            FasmLine(SetFeature(line)) if isinstance(line, str) else line
            for line in _parse_lines(text)
        )
    )


def parse_file(path: str | Path) -> FasmFile:
    """Parse a UTF-8 FASM file into a :class:`FasmFile`."""
    return parse_string(_read_file(path))
