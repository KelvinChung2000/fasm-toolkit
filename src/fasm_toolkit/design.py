"""FASM++, a superset of FASM that describes placed and routed designs.

A :class:`Design` is flat. The macros, the functions and the loops of a program
are not in it, because :func:`load_design` evaluates them on a device.
"""

from dataclasses import dataclass, field
from enum import Enum
from pathlib import Path
from typing import TypeAlias

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit._native import Device
from fasm_toolkit.device import Constant, PipName
from fasm_toolkit.model import Annotation, FasmLine, ValueFormat


@dataclass(frozen=True, slots=True)
class Header:
    """The name of a design and the part it targets."""

    name: str
    part: str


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

    ``line``, here and below, is the place in ``Design.files[file]``, and ``call`` the
    one in ``Design.calls`` of the call that made it. Equality ignores all three.
    """

    name: str
    value: str | Number
    annotations: tuple[Annotation, ...] = ()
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
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Instance:
    """A Bel in use. ``place`` is its name and ``kind`` its type."""

    name: str
    kind: str
    place: str
    statements: tuple[FasmLine | Setting | Lut, ...] = ()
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
    """A statement of a net."""

    kind: Outpin | Inpin | Route
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Net:
    """A net. ``constant`` is the one that drives it. A path can name it too.

    :func:`~fasm_toolkit.route_design` finds the paths of a net that has only pins.
    """

    name: str
    constant: Constant | None
    statements: tuple[NetStatement, ...]
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)
    call: int | None = field(default=None, compare=False)

    @property
    def source(self) -> Pin | Constant | None:
        """The constant or the pin of the first ``Outpin``, or None without both."""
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
        """The pins of the ``Inpin`` statements, without the ends of routes."""
        return tuple(s.kind.pin for s in self.statements if isinstance(s.kind, Inpin))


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


@dataclass(frozen=True, slots=True)
class WrittenDesign:
    """The text of a design.

    ``renamed`` has the old and the new name of each cell and net whose name the
    language does not allow.
    """

    text: str
    renamed: tuple[tuple[str, str], ...]


def load_design(path: Path, *, device: Device) -> Design:
    """Read a FASM or FASM++ file.

    A program and the files that it imports are evaluated on ``device``. Its gaps stay
    open. Raises :class:`~fasm_toolkit.DesignError` with each fault of the program,
    FasmLoadError, FasmSyntaxError or FasmValidationError.
    """
    design = _native.load_design(path, device=device)
    logger.debug("Loaded {} FASM++ item(s)", len(design.items))
    return design


def write_design(design: Design, *, device: Device) -> WrittenDesign:
    """Return the text of ``design``, which is FASM if it has only lines and no header.

    The text of FASM++ has no comments. :func:`load_design` gives the same design back.
    Raises :class:`~fasm_toolkit.DesignError` for a name that ``device`` lacks.
    """
    text, renamed = _native.write_design(design, device=device)
    return WrittenDesign(text=text, renamed=tuple(renamed))
