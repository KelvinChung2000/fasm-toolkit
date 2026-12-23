"""FASM++, a superset of FASM that describes placed and routed designs.

A :class:`Design` is flat. The macros, the functions and the loops of a version 2 file
are not in it, because :func:`load_design` evaluates them on a device.
"""

from dataclasses import dataclass, field
from enum import Enum, IntEnum
from pathlib import Path
from typing import TypeAlias

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit._native import Device
from fasm_toolkit.device import Constant, PipName
from fasm_toolkit.model import Annotation, FasmLine, ValueFormat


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
    """A setting of a Bel and its value. An option is a ``str``.

    ``comment``, here and below, is the text after a ``#`` on the same line, which only
    version 1 has. ``line`` is the place in ``Design.files[file]``, and ``call`` the one
    in ``Design.calls`` of the call that made it. Equality ignores all three.
    """

    name: str
    value: str | Number
    annotations: tuple[Annotation, ...] = ()
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)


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
    """``NAME.OUTPUT = FUNCTION``, the equation of one LUT output."""

    name: str
    output: str
    function: Expression
    annotations: tuple[Annotation, ...] = ()
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Instance:
    """A Bel in use. ``place`` is its name and ``kind`` its type.

    Version 1 has only lines, not settings and LUTs. ``closing_comment`` is the comment
    after the ``}``.
    """

    name: str
    kind: str
    place: str
    statements: tuple[FasmLine | Setting | Lut, ...] = ()
    comment: str | None = None
    closing_comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)

    @property
    def lines(self) -> tuple[FasmLine, ...]:
        """The FASM lines. They name features without the site's prefix."""
        return tuple(s for s in self.statements if isinstance(s, FasmLine))


@dataclass(frozen=True, slots=True)
class Pin:
    """``INSTANCE.NAME``, a pin of an instance."""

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


class Link(Enum):
    """How a route gets to a step. The path of a ``GAP`` is not known yet."""

    PATH = "->"
    GAP = "~>"


@dataclass(frozen=True, slots=True)
class Hop:
    """A step of a route and the link before it."""

    step: Pin | WireStep | Through
    link: Link = Link.PATH


@dataclass(frozen=True, slots=True)
class Route:
    """``START -> STEP ~> STEP``, a path through the fabric."""

    start: Pin | WireName | Constant
    hops: tuple[Hop, ...]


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

    Only version 1 has such comments. It has no ``Route``.
    """

    kind: Outpin | Inpin | PipName | Route | None
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Net:
    """A routed net. ``constant`` is the one that its first line names.

    A path can start at a constant too. ``closing_comment`` is the comment after the
    ``}``.
    """

    name: str
    constant: Constant | None
    statements: tuple[NetStatement, ...]
    comment: str | None = None
    closing_comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)

    @property
    def source(self) -> Pin | Constant | None:
        """The constant or the first ``outpin``, or None without both."""
        if self.constant is not None:
            return self.constant
        for statement in self.statements:
            match statement.kind:
                case Outpin(pin=pin):
                    return pin
                case Route(start=Constant() as constant):
                    return constant
        return None

    @property
    def sinks(self) -> tuple[Pin, ...]:
        """The pins of the ``inpin`` statements, without the ends of routes."""
        return tuple(s.kind.pin for s in self.statements if isinstance(s.kind, Inpin))

    @property
    def pips(self) -> tuple[PipName, ...]:
        """The PIPs of the ``pip`` statements, without those of routes."""
        return tuple(s.kind for s in self.statements if isinstance(s.kind, PipName))


@dataclass(frozen=True, slots=True)
class Region:
    """The tiles from ``first`` to ``last``, two corners."""

    first: str
    last: str


@dataclass(frozen=True, slots=True)
class Prohibit:
    """``prohibit(PART)``, a part of the device that a design does not use.

    A ``str`` is the name of a Bel. A wire stands for its node. The wires of a PIP stay
    free.
    """

    kind: str | WireName | PipName | Region
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Call:
    """A call of a macro or a function, such as ``u = column(...)``.

    ``call`` is the place in ``Design.calls`` of the call around it, which is before it.
    """

    text: str
    line: int | None
    file: int = 0
    call: int | None = None


Item: TypeAlias = FasmLine | Instance | Net | Prohibit


@dataclass(frozen=True, slots=True)
class Design:
    """A flat design. One of plain FASM has no header and holds only lines.

    ``files`` has the path of its file and of each file that it imports. It is empty for
    a text. ``calls`` has the calls that made a part of it. Equality ignores both.
    """

    header: Header | None
    items: tuple[Item, ...]
    files: tuple[Path, ...] = field(default=(), compare=False)
    calls: tuple[Call, ...] = field(default=(), compare=False)

    def to_string(self) -> str:
        """Return the text of a design of FASM or FASM++ version 1.

        The ``inpin`` statements of a net are before its ``pip`` statements. Raises
        FasmValidationError for version 2, which :func:`write_design` writes.
        """
        return _native.design_to_str(self)


@dataclass(frozen=True, slots=True)
class WrittenDesign:
    """The text of a design.

    ``renamed`` has the old and the new name of each cell and net whose name the
    language does not allow.
    """

    text: str
    renamed: tuple[tuple[str, str], ...]


def parse_design(text: str) -> Design:
    """Parse FASM or FASM++ version 1.

    Raises FasmSyntaxError or FasmValidationError. A text of version 2 needs a device,
    so only :func:`load_design` reads it.
    """
    design = _native.parse_design(text)
    logger.debug("Parsed {} FASM++ item(s)", len(design.items))
    return design


def parse_design_file(path: Path) -> Design:
    """Parse one UTF-8 file as :func:`parse_design` does."""
    return parse_design(path.read_text(encoding="utf-8"))


def load_design(path: Path, *, device: Device) -> Design:
    """Read a FASM or FASM++ file of any version.

    A program of version 2 and the files that it imports are evaluated on ``device``.
    Its gaps stay open. Raises :class:`~fasm_toolkit.DesignError` with each fault of the
    program, :class:`FasmLoadError`, or as :func:`parse_design` does.
    """
    design = _native.load_design(path, device=device)
    logger.debug("Loaded {} FASM++ item(s)", len(design.items))
    return design


def write_design(design: Design, *, device: Device) -> WrittenDesign:
    """Return ``design`` in the language of its version, FASM included.

    The text of version 2 has no comments. :func:`load_design` gives the same design
    back. Raises :class:`~fasm_toolkit.DesignError` for a name that ``device`` lacks.
    """
    text, renamed = _native.write_design(design, device=device)
    return WrittenDesign(text=text, renamed=tuple(renamed))
