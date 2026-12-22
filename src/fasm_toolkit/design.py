"""FASM++, a superset of FASM that describes placed and routed designs.

The native extension parses and writes the text. These classes hold the result.
"""

from dataclasses import dataclass, field
from enum import IntEnum
from pathlib import Path
from typing import TypeAlias

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit.device import Constant, PipName
from fasm_toolkit.model import FasmLine, ValueFormat


class Version(IntEnum):
    """A version of the FASM++ language."""

    V1 = 1
    V2 = 2


@dataclass(frozen=True, slots=True)
class Header:
    """The language version of a file, the design's name and the part it targets.

    ``version_comment`` is the text after a ``#`` on the ``fasmpp`` line, and
    ``design_comment`` the one on the ``design`` line.
    """

    version: Version
    name: str
    part: str
    version_comment: str | None = None
    design_comment: str | None = None


@dataclass(frozen=True, slots=True)
class Number:
    """A number that a setting takes, such as ``64'hF0F0``.

    ``width`` is the number before the ``'``, or None without one.
    """

    value: int
    value_format: ValueFormat = ValueFormat.PLAIN
    width: int | None = None


@dataclass(frozen=True, slots=True)
class Setting:
    """``attr NAME = VALUE``, a setting of a site. An option is a ``str``.

    ``comment``, here and below, is the text after a ``#`` on the same line.
    ``line`` is the place in the file. Equality ignores it.
    """

    name: str
    value: str | Number
    comment: str | None = None
    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Input:
    """An input pin of a LUT."""

    name: str


@dataclass(frozen=True, slots=True)
class Not:
    """``~operand``."""

    operand: "Expression"


@dataclass(frozen=True, slots=True)
class And:
    """``left & right``."""

    left: "Expression"
    right: "Expression"


@dataclass(frozen=True, slots=True)
class Xor:
    """``left ^ right``."""

    left: "Expression"
    right: "Expression"


@dataclass(frozen=True, slots=True)
class Or:
    """``left | right``."""

    left: "Expression"
    right: "Expression"


Expression: TypeAlias = bool | Input | Not | And | Xor | Or


@dataclass(frozen=True, slots=True)
class Lut:
    """``lut NAME OUTPUT = FUNCTION``, the equation of one LUT output."""

    name: str
    output: str
    function: Expression
    comment: str | None = None
    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Instance:
    """A site in use. Version 1 has only lines as ``statements``.

    ``closing_comment`` is the comment after the ``}``.
    """

    name: str
    site_type: str
    site: str
    statements: tuple[FasmLine | Setting | Lut, ...]
    comment: str | None = None
    closing_comment: str | None = None
    line: int | None = field(default=None, compare=False)

    @property
    def lines(self) -> tuple[FasmLine, ...]:
        """The FASM lines. They name features without the site's prefix."""
        return tuple(s for s in self.statements if isinstance(s, FasmLine))


@dataclass(frozen=True, slots=True)
class Pin:
    """A pin of an instance."""

    instance: str
    name: str


@dataclass(frozen=True, slots=True)
class WireName:
    """The names of a wire and its tile."""

    tile: str
    wire: str


@dataclass(frozen=True, slots=True)
class WireStep:
    """A wire that a route reaches. ``tile`` is None in the tile of the last wire."""

    tile: str | None
    wire: str


@dataclass(frozen=True, slots=True)
class Through:
    """A path through the inside of ``site``, from pin ``entry`` to pin ``exit``."""

    site: str
    entry: str
    exit: str


@dataclass(frozen=True, slots=True)
class Route:
    """``route START -> STEP -> STEP``, a path through the fabric."""

    start: Pin | WireName | Constant
    steps: tuple[Pin | WireStep | Through, ...]


@dataclass(frozen=True, slots=True)
class Outpin:
    """The pin that drives a net."""

    pin: Pin


@dataclass(frozen=True, slots=True)
class Inpin:
    """A pin that a net drives."""

    pin: Pin


@dataclass(frozen=True, slots=True)
class NetStatement:
    """A statement of a net. ``kind`` is None for a comment on its own line.

    A :class:`~fasm_toolkit.PipName` is a PIP of the net. Version 1 has no ``Route``.
    """

    kind: Outpin | Inpin | PipName | Route | None
    comment: str | None = None
    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Net:
    """A routed net. ``constant`` is set when tie-off sites drive it.

    ``closing_comment`` is the comment after the ``}``.
    """

    name: str
    constant: Constant | None
    statements: tuple[NetStatement, ...]
    comment: str | None = None
    closing_comment: str | None = None
    line: int | None = field(default=None, compare=False)

    @property
    def source(self) -> Pin | Constant | None:
        """The constant or the first ``outpin``, or None without both."""
        if self.constant is not None:
            return self.constant
        outpins = (s.kind.pin for s in self.statements if isinstance(s.kind, Outpin))
        return next(outpins, None)

    @property
    def sinks(self) -> tuple[Pin, ...]:
        """The pins of the ``inpin`` statements, without the ends of routes."""
        return tuple(s.kind.pin for s in self.statements if isinstance(s.kind, Inpin))

    @property
    def pips(self) -> tuple[PipName, ...]:
        """The PIPs of the ``pip`` statements, without those of routes."""
        return tuple(s.kind for s in self.statements if isinstance(s.kind, PipName))


@dataclass(frozen=True, slots=True)
class Design:
    """A FASM++ file. A plain FASM file has no header and holds only lines."""

    header: Header | None
    items: tuple[FasmLine | Instance | Net, ...]

    def to_string(self) -> str:
        """Return FASM++ text that parses to the same design.

        Version 1 writes the ``inpin`` statements of a net before its ``pip``
        statements. A route leaves out a tile that does not change.
        """
        return _native.design_to_str(self)


def parse_design(text: str) -> Design:
    """Parse FASM++ text. Raises FasmSyntaxError or FasmValidationError.

    Every FASM file is also a FASM++ file.
    """
    design = _native.parse_design(text)
    logger.debug("Parsed {} FASM++ item(s)", len(design.items))
    return design


def parse_design_file(path: Path) -> Design:
    """Parse a UTF-8 FASM++ file. Raises as :func:`parse_design` does."""
    return parse_design(path.read_text(encoding="utf-8"))
