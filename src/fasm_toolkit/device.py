"""The typed interface through which tools read device data."""

from dataclasses import dataclass
from enum import Enum, auto
from typing import NewType, Protocol

from fasm_toolkit.model import SetFasmFeature

TileId = NewType("TileId", int)
WireId = NewType("WireId", int)
PipId = NewType("PipId", int)
SiteId = NewType("SiteId", int)
NodeId = NewType("NodeId", int)


class Constant(Enum):
    """A net that tie-off sites drive."""

    GND = "gnd"
    VCC = "vcc"


class PipKind(Enum):
    """How a PIP is configured."""

    PROGRAMMABLE = auto()
    """Configuration bits select it."""
    ALWAYS = auto()
    """A permanent connection, without bits."""
    DEFAULT = auto()
    """Connected when nothing else drives the destination, without bits."""
    HINT = auto()
    """A router hint that two outputs carry the same value, without bits."""
    UNDOCUMENTED = auto()
    """The device has the PIP, but the database has no feature for it."""


@dataclass(frozen=True, slots=True)
class TileFeature:
    """A known feature that is not a PIP, such as ``SLICEM_X0.AFF.ZINI``."""

    tile: TileId
    name: str


@dataclass(frozen=True, slots=True)
class SiteFeature:
    """A feature that ``site`` calls ``name``."""

    site: SiteId
    name: str


class PinDirection(Enum):
    """Whether a site pin drives its wire."""

    INPUT = auto()
    OUTPUT = auto()


@dataclass(frozen=True, slots=True)
class SitePin:
    """A pin of a site."""

    site: SiteId
    name: str
    direction: PinDirection


@dataclass(frozen=True, slots=True)
class PipName:
    """The names of a PIP from ``source`` to ``destination`` inside ``tile``."""

    tile: str
    source: str
    destination: str

    def __str__(self) -> str:
        """Return the PIP as a FASM++ file writes it."""
        return f"{self.tile} {self.source} -> {self.destination}"


class Device(Protocol):
    """One device. An unknown name raises :class:`~fasm_toolkit.UnknownNameError`."""

    @property
    def part(self) -> str:
        """The part, such as ``xc7a35tcsg324-1``."""
        ...

    def tile(self, name: str) -> TileId:
        """Return the tile called ``name``."""
        ...

    def wire(self, *, tile: TileId, name: str) -> WireId:
        """Return the wire called ``name`` in ``tile``."""
        ...

    def pip(self, *, source: WireId, destination: WireId) -> PipId:
        """Return the PIP from ``source`` to ``destination``.

        Each direction of a bidirectional PIP has its own ID.
        """
        ...

    def kind(self, pip: PipId) -> PipKind:
        """Return how ``pip`` is configured."""
        ...

    def feature(self, pip: PipId) -> SetFasmFeature:
        """Return the feature that names ``pip``.

        Raises :class:`~fasm_toolkit.UndocumentedPipError` if it has none.
        """
        ...

    def resolve(self, feature: SetFasmFeature) -> PipId | TileFeature:
        """Return what ``feature`` configures. Every addressed bit must exist."""
        ...

    def endpoints(self, pip: PipId) -> tuple[WireId, WireId]:
        """Return the source and destination of ``pip``."""
        ...

    def node(self, wire: WireId) -> NodeId:
        """Return the node of ``wire``. Wires joined across tiles share a node."""
        ...

    def downhill(self, node: NodeId) -> tuple[PipId, ...]:
        """Return the PIPs that ``node`` can drive, in every tile it crosses."""
        ...

    def uphill(self, node: NodeId) -> tuple[PipId, ...]:
        """Return the PIPs that can drive ``node``, in every tile it crosses."""
        ...

    def pip_name(self, pip: PipId) -> PipName:
        """Return the tile and wires that name ``pip``."""
        ...

    def pins(self, node: NodeId) -> tuple[SitePin, ...]:
        """Return the site pins on ``node``."""
        ...

    def tie_off(self, wire: WireId) -> Constant | None:
        """Return the constant that a tie-off site drives onto ``wire``, if any."""
        ...

    def site(self, name: str) -> SiteId:
        """Return the site called ``name``, such as ``SLICE_X64Y50``."""
        ...

    def site_name(self, site: SiteId) -> str:
        """Return the name of ``site``, such as ``SLICE_X64Y50``."""
        ...

    def site_type(self, site: SiteId) -> str:
        """Return the type of ``site``, such as ``SLICEM``."""
        ...

    def pin(self, *, site: SiteId, name: str) -> WireId:
        """Return the wire at the pin called ``name`` of ``site``."""
        ...

    def site_feature(self, *, site: SiteId, name: str) -> str:
        """Return the full name of the feature that ``site`` calls ``name``.

        Raises :class:`~fasm_toolkit.UnsupportedSiteError` for a site type whose
        prefix is not known.
        """
        ...

    def find_site_feature(self, name: str) -> SiteFeature | None:
        """Return the site feature with the full name ``name``, if a site has it."""
        ...

    def site_through(self, pip: PipId) -> SiteId | None:
        """Return the site that ``pip`` passes through, if any."""
        ...

    def is_clock_pip(self, pip: PipId) -> bool:
        """Return whether ``pip`` may need more than its ``configuration``.

        The global clock network has features that switch on whole rows or
        columns, such as ``HCLK_R_X103Y78.ENABLE_BUFFER.HCLK_CK_BUFHCLK0``.
        """
        ...

    def configuration(self, pip: PipId) -> tuple[SetFasmFeature, ...]:
        """Return the features that switch ``pip`` on.

        Raises :class:`~fasm_toolkit.UnsupportedSiteError` if ``pip`` passes
        through a site in a way whose features are not known.
        """
        ...
