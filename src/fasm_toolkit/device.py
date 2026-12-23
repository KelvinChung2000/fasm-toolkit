"""The IDs, enums and records that :class:`~fasm_toolkit.Device` takes and gives."""

from dataclasses import dataclass
from enum import Enum, auto
from typing import NewType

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
    """The device has the PIP, but the chip database has no feature for it."""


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
class PortWire:
    """A name of a macro for a pin or a wire that a net outside can join.

    ``direction`` is ``OUTPUT`` if the driver of the net is in the macro.
    """

    name: str
    wire: WireId
    direction: PinDirection


@dataclass(frozen=True, slots=True)
class Footprint:
    """What a macro uses of a device at one place, in the order of its text.

    ``sites`` has the sites of its cells, then those that its PIPs pass through.
    """

    sites: tuple[SiteId, ...]
    pips: tuple[PipId, ...]
    ports: tuple[PortWire, ...]


@dataclass(frozen=True, slots=True)
class PipName:
    """The names of a PIP from ``source`` to ``destination`` inside ``tile``."""

    tile: str
    source: str
    destination: str

    def __str__(self) -> str:
        """Return the PIP as FASM++ 1 writes it."""
        return f"{self.tile} {self.source} -> {self.destination}"

    @property
    def path(self) -> str:
        """The PIP as FASM++ 2 writes it, such as ``INT_X0Y0/A -> B``."""
        return f"{self.tile}/{self.source} -> {self.destination}"
