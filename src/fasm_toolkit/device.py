"""The typed interface through which tools read device data."""

from dataclasses import dataclass
from enum import Enum, auto
from typing import NewType, Protocol

from fasm_toolkit.model import SetFasmFeature

TileId = NewType("TileId", int)
WireId = NewType("WireId", int)
PipId = NewType("PipId", int)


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


class Device(Protocol):
    """One device. An unknown name raises :class:`~fasm_toolkit.UnknownNameError`."""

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
