"""FASM++, a superset of FASM that describes placed and routed designs.

The native extension parses and writes the text. These classes hold the result.
"""

from dataclasses import dataclass, field
from enum import Enum, IntEnum
from pathlib import Path
from typing import TypeAlias

from loguru import logger

from fasm_toolkit import _native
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
    """``attr NAME = VALUE``, a setting of a site. An option is a ``str``.

    ``comment``, here and below, is the text after a ``#`` on the same line. ``line`` is
    the place in ``Design.files[file]``. Equality ignores both.
    """

    name: str
    value: str | Number
    annotations: tuple[Annotation, ...] = ()
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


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
    annotations: tuple[Annotation, ...] = ()
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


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
    file: int = field(default=0, compare=False)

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
class AllCopies:
    """``"NAME[*]"``, all the copies of the array ``array``."""

    array: str


@dataclass(frozen=True, slots=True)
class PortRef:
    """``port COPY PORT``, a port of a placed macro."""

    placement: str | AllCopies
    port: str


class Link(Enum):
    """How a route gets to a step. The path of a ``GAP`` is not known yet."""

    PATH = "->"
    GAP = "~>"


@dataclass(frozen=True, slots=True)
class Hop:
    """A step of a route and the link before it."""

    step: Pin | WireStep | Through | PortRef
    link: Link = Link.PATH


@dataclass(frozen=True, slots=True)
class Route:
    """``route START -> STEP ~> STEP``, a path through the fabric."""

    start: Pin | WireName | Constant | PortRef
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

    A :class:`~fasm_toolkit.PipName` is a PIP of the net. Version 1 has no ``Route``.
    """

    kind: Outpin | Inpin | PipName | Route | None
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


@dataclass(frozen=True, slots=True)
class Port:
    """``port NAME at PLACE``, where nets outside a macro join a net of the macro."""

    name: str
    at: WireName | Pin


@dataclass(frozen=True, slots=True)
class Net:
    """A routed net. ``constant`` is set when tie-off sites drive it.

    Only a net of a macro has a ``port``. Place and route keeps a ``fixed`` net as it
    is. ``closing_comment`` is the comment after the ``}``.
    """

    name: str
    constant: Constant | None
    statements: tuple[NetStatement, ...]
    comment: str | None = None
    closing_comment: str | None = None
    line: int | None = field(default=None, compare=False)
    port: Port | None = None
    fixed: bool = False
    file: int = field(default=0, compare=False)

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
class Included:
    """What an ``include`` adds to a design. The names in ``items`` have the prefix.

    The file is at ``Design.files[file]``. ``items`` is empty if the file is already
    there with the same prefix.
    """

    header: Header
    items: tuple["Item", ...]
    file: int = field(compare=False)


@dataclass(frozen=True, slots=True)
class Include:
    """``include PATH as PREFIX``. ``path`` is relative to the file that has it.

    ``included`` is None until :func:`load_design` reads that file.
    """

    path: str
    prefix: str | None = None
    comment: str | None = None
    included: Included | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


@dataclass(frozen=True, slots=True)
class Placement:
    """``place MACRO as NAME at SITE, SITE``, one copy of a macro for each site.

    Place and route keeps ``fixed`` copies as they are.
    """

    macro_name: str
    name: str
    sites: tuple[str, ...]
    fixed: bool = False
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


@dataclass(frozen=True, slots=True)
class PortSlice:
    """``NAME``, or ``NAME[3:1]`` for the ports ``NAME[3]``, ``NAME[2]``, ``NAME[1]``.

    ``range`` has the first and the last index, and may count up or down.
    """

    name: str
    range: tuple[int, int] | None = None


@dataclass(frozen=True, slots=True)
class Chain:
    """``chain ARRAY SOURCE -> DESTINATION``.

    Joins the ports ``source`` of each copy to the ports ``destination`` of the next.
    """

    array: str
    source: PortSlice
    destination: PortSlice
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


@dataclass(frozen=True, slots=True)
class Region:
    """The tiles from ``first`` to ``last``, two corners.

    The wires in ``except_wires`` stay free in each of them.
    """

    first: str
    last: str
    except_wires: tuple[str, ...] = ()


@dataclass(frozen=True, slots=True)
class Reserve:
    """``reserve``, a part of the device that the nets and instances stay out of.

    ``kind`` is the name of a site, a wire or a region.
    """

    kind: str | WireName | Region
    comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


@dataclass(frozen=True, slots=True)
class Comment:
    """A comment on its own line in a macro. ``text`` is the part after the ``#``."""

    text: str
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


@dataclass(frozen=True, slots=True)
class Macro:
    """Instances and nets that ``place`` copies.

    A copy moves by the distance between the site of the instance ``anchor`` and its
    new site. ``closing_comment`` is the comment after the ``}``.
    """

    name: str
    anchor: str
    items: tuple[Instance | Net | Placement | Chain | Comment, ...]
    comment: str | None = None
    closing_comment: str | None = None
    line: int | None = field(default=None, compare=False)
    file: int = field(default=0, compare=False)


Item: TypeAlias = (
    FasmLine | Instance | Net | Include | Macro | Placement | Chain | Reserve
)


@dataclass(frozen=True, slots=True)
class Design:
    """A FASM++ file. A plain FASM file has no header and holds only lines.

    ``files`` has the path of the file and of each file that it includes. It is empty
    for a text. Equality ignores it. An item of an included file is in its ``Include``.
    """

    header: Header | None
    items: tuple[Item, ...]
    files: tuple[Path, ...] = field(default=(), compare=False)

    def to_string(self) -> str:
        """Return the FASM++ text of the file, with its ``include`` statements.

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
    """Parse one UTF-8 FASM++ file. Raises as :func:`parse_design` does.

    Its ``include`` statements stay. :func:`load_design` reads those files too.
    """
    return parse_design(path.read_text(encoding="utf-8"))


def load_design(path: Path) -> Design:
    """Read a FASM++ file, and each file that it includes into its ``Include``.

    Raises :class:`FasmLoadError`, or as :func:`parse_design` does. ``as "cpu"`` puts
    ``cpu/`` before the names of instances, nets, macros and copies of that file, but
    not inside a macro. A file adds nothing the second time with the same prefix.
    """
    design = _native.load_design(path)
    logger.debug("Loaded {} FASM++ item(s)", len(design.items))
    return design
