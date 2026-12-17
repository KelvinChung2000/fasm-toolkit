"""Build FASM from Python, with nested scopes for dotted feature names."""

import re
from collections.abc import Generator, Iterable
from contextlib import contextmanager
from typing import Self

from loguru import logger

from fasm_toolkit.errors import FasmBuildError, FasmValidationError
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import Address, FasmFeature, FasmLine, ValueFormat

_FEATURE_RE = re.compile(r"[a-zA-Z][0-9a-zA-Z_]*(?:\.[a-zA-Z][0-9a-zA-Z_]*)*")
_ANNOTATION_NAME_RE = re.compile(r"[.a-zA-Z][0-9a-zA-Z_]*")


def validate_feature_name(name: str) -> str:
    """Return ``name`` if it is a valid FASM feature name, else raise."""
    if not name:
        raise FasmBuildError("feature name must be a non-empty string")
    if _FEATURE_RE.fullmatch(name) is None:
        raise FasmBuildError(
            f"invalid feature name {name!r}: must match the FASM feature "
            f"pattern {_FEATURE_RE.pattern}"
        )
    return name


def validate_annotation_name(name: str) -> str:
    """Return ``name`` if it is a valid FASM annotation name, else raise."""
    if not name:
        raise FasmBuildError("annotation name must be a non-empty string")
    if _ANNOTATION_NAME_RE.fullmatch(name) is None:
        raise FasmBuildError(
            f"invalid annotation name {name!r}: must match the FASM annotation "
            f"pattern {_ANNOTATION_NAME_RE.pattern}"
        )
    return name


def bits(high: int, low: int) -> Address:
    """Return the address ``[high:low]``, with the high bit first as in FASM.

    >>> bits(15, 0)
    Address(low=0, high=15)
    """
    if isinstance(high, bool) or isinstance(low, bool):
        raise FasmBuildError("bits() expects two ints (high, low), not bools")
    return _address(low=low, high=high)


def _address(*, low: int, high: int | None) -> Address:
    """Build an :class:`Address`, surfacing its range check as FasmBuildError."""
    try:
        return Address(low=low, high=high)
    except ValueError as exc:
        raise FasmBuildError(str(exc)) from exc


def _resolve_address(*, at: int | Address | None, width: int | None) -> Address | None:
    """Turn the ``at`` / ``width`` arguments into a single address (or ``None``)."""
    if at is not None and width is not None:
        raise FasmBuildError(
            "pass either 'at' (an explicit address) or 'width' (shorthand for "
            "[width-1:0]), not both"
        )
    if width is not None:
        if isinstance(width, bool) or not isinstance(width, int):
            raise FasmBuildError(f"width must be an int, got {type(width).__name__}")
        if width < 1:
            raise FasmBuildError(f"width must be >= 1, got {width}")
        return _address(low=0, high=width - 1)
    if at is None:
        return None
    if isinstance(at, Address):
        return at
    if isinstance(at, bool) or not isinstance(at, int):
        raise FasmBuildError(f"'at' must be an int or Address, got {type(at).__name__}")
    return _address(low=at, high=None)


def coerce_lines(lines: FasmLine | Iterable[FasmLine]) -> tuple[FasmLine, ...]:
    """Return one line or an iterable of lines as a tuple."""
    if isinstance(lines, FasmLine):
        return (lines,)
    if not isinstance(lines, Iterable):
        raise FasmBuildError(
            f"expected a FasmLine or an iterable of FasmLine, got "
            f"{type(lines).__name__}"
        )
    result = tuple(lines)
    for line in result:
        if not isinstance(line, FasmLine):
            raise FasmBuildError(
                f"expected FasmLine objects, got {type(line).__name__}"
            )
    return result


def default_value_format(address: Address | None) -> ValueFormat:
    """Hex for an addressed value, plain decimal for a bare value (per the spec)."""
    return ValueFormat.PLAIN if address is None else ValueFormat.VERILOG_HEX


def check_feature(feature: FasmFeature) -> None:
    """Raise FasmBuildError unless the value fits the bits it is written to."""
    try:
        feature.checked_width()
    except FasmValidationError as exc:
        hint = (
            "; without an address it is one bit wide, so pass at= or width="
            if feature.address is None and feature.value > 1
            else ""
        )
        raise FasmBuildError(f"{exc}{hint}") from exc


class FasmBuilder:
    r"""Collect FASM lines, then :meth:`build` an immutable file.

    >>> FasmBuilder().set("LUT.INIT", 0xABCD, width=16).build().to_string()
    "LUT.INIT[15:0] = 16'hABCD\n"
    """

    def __init__(self) -> None:
        self._lines: list[FasmLine] = []
        self._scopes: list[str] = []

    @contextmanager
    def scope(self, prefix: str) -> Generator[Self]:
        """Add ``prefix.`` to every feature name in the block. Scopes nest."""
        if not prefix:
            raise FasmBuildError("scope prefix must be a non-empty string")
        self._scopes.append(prefix)
        logger.debug("enter scope {!r} (depth {})", prefix, len(self._scopes))
        try:
            yield self
        finally:
            self._scopes.pop()
            logger.debug("exit scope {!r}", prefix)

    def _resolve_name(self, name: str) -> str:
        if not name:
            raise FasmBuildError("feature name must be a non-empty string")
        return validate_feature_name(".".join((*self._scopes, name)))

    def set(
        self,
        name: str,
        value: int,
        *,
        at: int | Address | None = None,
        width: int | None = None,
        value_format: ValueFormat | None = None,
    ) -> Self:
        """Add ``name[...] = value``.

        ``at`` is one bit or a range from :func:`bits`. ``width=N`` means
        ``[N-1:0]``. ``value_format`` defaults to hex with an address, else decimal.
        """
        address = _resolve_address(at=at, width=width)
        if value_format is None:
            value_format = default_value_format(address)
        feature = FasmFeature(
            name=self._resolve_name(name), value=value, value_format=value_format
        ).with_address(address)
        check_feature(feature)
        self._lines.append(FasmLine(feature))
        return self

    def enable(
        self,
        name: str,
        *,
        at: int | Address | None = None,
        width: int | None = None,
    ) -> Self:
        """Add a feature without a value, which sets it to one."""
        address = _resolve_address(at=at, width=width)
        feature = FasmFeature(self._resolve_name(name)).with_address(address)
        self._lines.append(FasmLine(feature))
        return self

    def clear(
        self,
        name: str,
        *,
        at: int | Address | None = None,
        width: int | None = None,
    ) -> Self:
        """Add an explicit zero, e.g. ``F[3] = 1'h0``."""
        return self.set(name, 0, at=at, width=width)

    def comment(self, text: str) -> Self:
        """Add a comment line ``#<text>``. Start it with a space for ``# text``."""
        if "\n" in text or "\r" in text:
            raise FasmBuildError("comment text must not contain a newline")
        self._lines.append(FasmLine(comment=text))
        return self

    def line(self, line: FasmLine) -> Self:
        """Add one :class:`FasmLine` as it is."""
        if not isinstance(line, FasmLine):
            raise FasmBuildError(
                f"line() expects a FasmLine, got {type(line).__name__}"
            )
        self._lines.append(line)
        return self

    def extend(self, lines: FasmLine | Iterable[FasmLine]) -> Self:
        """Add one line or an iterable of lines as they are."""
        self._lines.extend(coerce_lines(lines))
        return self

    def build(self) -> FasmFile:
        """Return the collected lines as an immutable :class:`FasmFile`."""
        logger.debug("build: {} line(s)", len(self._lines))
        return FasmFile(tuple(self._lines))
