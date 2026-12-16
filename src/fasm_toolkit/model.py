"""Immutable types for the parts of a FASM line."""

import re
from dataclasses import dataclass
from enum import Enum
from typing import NamedTuple, Self

from fasm_toolkit.errors import FasmValidationError

__all__ = ["Address", "Annotation", "FasmLine", "SetFasmFeature", "ValueFormat"]

_ESCAPED_CHARACTER = re.compile(r"\\(.)")


class ValueFormat(Enum):
    """How a FASM value was written, so it can be reproduced on output."""

    PLAIN = 0
    """A bare decimal with no size or radix, e.g. ``42``."""
    VERILOG_DECIMAL = 1
    """A sized decimal, e.g. ``8'd42``."""
    VERILOG_HEX = 2
    """A sized hexadecimal, e.g. ``8'h2A``."""
    VERILOG_BINARY = 3
    """A sized binary, e.g. ``8'b101010``."""
    VERILOG_OCTAL = 4
    """A sized octal, e.g. ``8'o52``."""


@dataclass(frozen=True, slots=True)
class Address:
    """A single bit ``[low]``, or a range ``[high:low]``.

    ``high`` is None for a single bit, which keeps ``[17]`` and ``[17:17]``
    distinct. Raises ValueError for a negative index or a reversed range.
    """

    low: int
    high: int | None = None

    def __post_init__(self) -> None:
        """Reject negative indices and ranges with high below low."""
        if self.low < 0:
            raise ValueError(f"address index must be non-negative, got {self.low}")
        if self.high is not None and self.high < self.low:
            raise ValueError(f"address high ({self.high}) must be >= low ({self.low})")

    @property
    def width(self) -> int:
        """Number of bits the address spans."""
        return 1 if self.high is None else self.high - self.low + 1


class SetFasmFeature(NamedTuple):
    """A feature assignment such as ``feature[31:0] = 42``.

    ``value_format`` is None for a feature written without a value, which sets
    it to one. Construction does not validate; :meth:`checked_width` does.
    """

    feature: str
    start: int | None = None
    """Lowest bit of the address, or None without an address."""
    end: int | None = None
    """Highest bit of a range, or None for a single bit."""
    value: int = 1
    value_format: ValueFormat | None = None

    @property
    def address(self) -> Address | None:
        """The address as one value, or None without an address."""
        return None if self.start is None else Address(low=self.start, high=self.end)

    def with_address(self, address: Address | None) -> Self:
        """Return a copy at ``address``."""
        if address is None:
            return self._replace(start=None, end=None)
        return self._replace(start=address.low, end=address.high)

    @property
    def width(self) -> int:
        """Number of bits addressed. Raises FasmValidationError if malformed."""
        start, end = self.start, self.end
        if start is None:
            if end is None:
                return 1
        elif start >= 0:
            if end is None:
                return 1
            if end >= start:
                return end - start + 1
        raise FasmValidationError(
            f"invalid address start={start}, end={end} for feature {self.feature}"
        )

    def checked_width(self) -> int:
        """Return the width, or raise FasmValidationError if the value overflows it."""
        width = self.width
        if self.value < 0:
            raise FasmValidationError(
                f"value {self.value} must be non-negative for feature {self.feature}"
            )
        if self.value.bit_length() > width:
            raise FasmValidationError(
                f"value {self.value} does not fit in width {width} "
                f"for feature {self.feature}"
            )
        return width


class Annotation(NamedTuple):
    r"""A ``name = "value"`` annotation.

    ``value`` is the text between the quotes as written in the file, so a quote
    inside it is ``\"``. :attr:`text` and :meth:`from_text` handle the escapes.
    """

    name: str
    value: str

    @classmethod
    def from_text(cls, name: str, text: str) -> Self:
        """Build an annotation from plain text, adding escapes where needed."""
        return cls(name, text.replace("\\", "\\\\").replace('"', '\\"'))

    @property
    def text(self) -> str:
        """The value with its escapes resolved."""
        return _ESCAPED_CHARACTER.sub(r"\1", self.value)


class FasmLine(NamedTuple):
    """One FASM line. Absent parts are None.

    The comment excludes the leading ``#`` but keeps any whitespace after it.
    """

    set_feature: SetFasmFeature | None = None
    annotations: tuple[Annotation, ...] | None = None
    comment: str | None = None

    @property
    def is_blank(self) -> bool:
        """True when the line has no feature, annotations or comment."""
        return (
            self.set_feature is None and not self.annotations and self.comment is None
        )
