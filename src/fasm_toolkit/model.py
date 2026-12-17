"""Immutable types for the parts of a FASM line."""

import re
from collections.abc import Iterator
from dataclasses import dataclass
from enum import Enum
from typing import NamedTuple, Self

from fasm_toolkit.errors import FasmValidationError

_ESCAPED_CHARACTER = re.compile(r"\\(.)")
_ANNOTATION_VALUE = re.compile(r'(?:[^"\\\n]|\\["\\])*')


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

    def render(self, value: int, *, width: int) -> str:
        """Return ``value`` as FASM text. ``PLAIN`` text has no width."""
        match self:
            case ValueFormat.PLAIN:
                return str(value)
            case ValueFormat.VERILOG_HEX:
                return f"{width}'h{value:X}"
            case ValueFormat.VERILOG_DECIMAL:
                return f"{width}'d{value}"
            case ValueFormat.VERILOG_OCTAL:
                return f"{width}'o{value:o}"
            case ValueFormat.VERILOG_BINARY:
                return f"{width}'b{value:b}"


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


class FasmFeature(NamedTuple):
    """A feature assignment such as ``feature[31:0] = 42``.

    ``value_format`` is None for a feature written without a value, which sets
    it to one. Construction does not validate; :meth:`checked_width` does.
    """

    name: str
    low: int | None = None
    """Lowest bit of the address, or None without an address."""
    high: int | None = None
    """Highest bit of a range, or None for a single bit."""
    value: int = 1
    value_format: ValueFormat | None = None

    @property
    def address(self) -> Address | None:
        """The address as one value, or None without an address."""
        return None if self.low is None else Address(low=self.low, high=self.high)

    def with_address(self, address: Address | None) -> Self:
        """Return a copy at ``address``."""
        if address is None:
            return self._replace(low=None, high=None)
        return self._replace(low=address.low, high=address.high)

    @property
    def width(self) -> int:
        """Number of bits addressed. Raises FasmValidationError if malformed."""
        low, high = self.low, self.high
        if low is None:
            if high is None:
                return 1
        elif low >= 0:
            if high is None:
                return 1
            if high >= low:
                return high - low + 1
        raise FasmValidationError(
            f"invalid address low={low}, high={high} for feature {self.name}"
        )

    def checked_width(self) -> int:
        """Return the width, or raise FasmValidationError if the value overflows it."""
        width = self.width
        if self.value < 0:
            raise FasmValidationError(
                f"value {self.value} must be non-negative for feature {self.name}"
            )
        if self.value.bit_length() > width:
            raise FasmValidationError(
                f"value {self.value} does not fit in width {width} "
                f"for feature {self.name}"
            )
        return width

    def is_under(self, prefix: str) -> bool:
        """Whether the name is ``prefix`` or starts with ``prefix`` and a dot."""
        return self.name == prefix or self.name.startswith(f"{prefix}.")

    def canonical_bits(self) -> Iterator[Self]:
        """Yield one width-one, value-one feature per set bit."""
        self.checked_width()
        base = self.low or 0
        for offset in range(self.value.bit_length()):
            if self.value >> offset & 1:
                yield type(self)(self.name, base + offset or None)

    def to_string(self) -> str:
        """Return FASM text, e.g. ``a[3:0] = 4'b1010``.

        Raises FasmValidationError if the text could not represent the feature.
        """
        text, low, high, value, value_format = self
        width = self.checked_width()
        if high is not None:
            text += f"[{high}:{low}]"
        elif low is not None:
            text += f"[{low}]"
        if value_format is not None:
            return f"{text} = {value_format.render(value, width=width)}"
        if value != 1:
            raise FasmValidationError(f"value {value} needs a value_format: {self}")
        return text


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

    def to_string(self) -> str:
        """Return FASM text. Raises FasmValidationError for an unescaped value."""
        name, value = self
        if _ANNOTATION_VALUE.fullmatch(value) is None:
            raise FasmValidationError(
                f"annotation {name} has an unescaped value {value!r}; "
                f"build it with Annotation.from_text()"
            )
        return f'{name} = "{value}"'


class FasmLine(NamedTuple):
    """One FASM line. Absent parts are None.

    The comment excludes the leading ``#`` but keeps any whitespace after it.
    """

    feature: FasmFeature | None = None
    annotations: tuple[Annotation, ...] | None = None
    comment: str | None = None

    @property
    def is_blank(self) -> bool:
        """True when the line has no feature, annotations or comment."""
        return self.feature is None and not self.annotations and self.comment is None

    def to_string(self) -> str:
        """Return FASM text without a newline. A blank line gives an empty string."""
        feature, annotations, comment = self
        parts: list[str] = []
        if feature is not None:
            parts.append(feature.to_string())
        if annotations:
            texts = (annotation.to_string() for annotation in annotations)
            parts.append(f"{{ {', '.join(texts)} }}")
        if comment is not None:
            parts.append(f"#{comment}")
        return " ".join(parts)
