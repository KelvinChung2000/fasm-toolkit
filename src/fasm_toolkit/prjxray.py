"""Read a Project X-Ray database as a :class:`~fasm_toolkit.device.Device`."""

import json
from bisect import bisect_right
from collections import defaultdict
from collections.abc import Iterator
from dataclasses import dataclass
from itertools import accumulate
from pathlib import Path
from typing import Literal, NotRequired, Self, TypedDict

from loguru import logger

from fasm_toolkit.device import (
    Device,
    PipId,
    PipKind,
    TileFeature,
    TileId,
    WireId,
)
from fasm_toolkit.errors import (
    DeviceDatabaseError,
    UndocumentedPipError,
    UnknownNameError,
)
from fasm_toolkit.model import SetFasmFeature

_WORD_BITS = 32

_PSEUDO_PIP_KINDS = {
    "always": PipKind.ALWAYS,
    "default": PipKind.DEFAULT,
    "hint": PipKind.HINT,
}


class _PipJson(TypedDict):
    src_wire: str
    dst_wire: str
    is_directional: Literal["0", "1"]


class _TileTypeJson(TypedDict):
    wires: dict[str, object]
    pips: dict[str, _PipJson]


class _AliasJson(TypedDict):
    type: str
    start_offset: int


class _BitsJson(TypedDict):
    words: int
    alias: NotRequired[_AliasJson]


class _TileJson(TypedDict):
    type: str
    bits: dict[str, _BitsJson]


@dataclass(frozen=True, slots=True)
class _Alias:
    """Words of another tile type whose features a tile borrows."""

    tile_type: str
    first_word: int
    words: int

    def covers(self, bit: str) -> bool:
        _, _, position = bit.removeprefix("!").partition("_")
        word = int(position) // _WORD_BITS
        return self.first_word <= word < self.first_word + self.words


@dataclass(frozen=True, slots=True)
class _TileKind:
    """Tiles with equal kinds have the same wires, PIPs and features."""

    tile_type: str
    alias: _Alias | None


@dataclass(frozen=True, slots=True)
class _Arc:
    source: int
    destination: int
    feature: str
    kind: PipKind


@dataclass(frozen=True, slots=True)
class _TileType:
    name: str
    wires: dict[str, int]
    arcs: tuple[_Arc, ...]
    arc_by_wires: dict[tuple[int, int], int]
    arc_by_feature: dict[str, int]
    feature_bits: dict[str, frozenset[int]]


def _database_rows(path: Path, *, tile_type: str) -> Iterator[tuple[str, str]]:
    """Yield each feature name without its tile type, and the rest of its row."""
    if not path.exists():
        return
    for row in path.read_text(encoding="utf-8").splitlines():
        name, _, rest = row.partition(" ")
        prefix, _, feature = name.partition(".")
        if prefix != tile_type or not feature:
            raise DeviceDatabaseError(f"{path}: {name!r} is not a {tile_type} feature")
        yield feature, rest.strip()


def _split_bit(feature: str) -> tuple[str, int]:
    name, bracket, index = feature.partition("[")
    return name, int(index.removesuffix("]")) if bracket else 0


def _read_pseudo_pips(root: Path, *, tile_type: str) -> dict[str, PipKind]:
    path = root / f"ppips_{tile_type.lower()}.db"
    kinds: dict[str, PipKind] = {}
    for feature, tag in _database_rows(path, tile_type=tile_type):
        if tag not in _PSEUDO_PIP_KINDS:
            raise DeviceDatabaseError(f"{path}: unknown pseudo PIP tag {tag!r}")
        kinds[feature] = _PSEUDO_PIP_KINDS[tag]
    return kinds


def _tile_kind(tile: _TileJson) -> _TileKind:
    aliases = [
        _Alias(
            tile_type=block["alias"]["type"],
            first_word=block["alias"]["start_offset"],
            words=block["words"],
        )
        for block in tile["bits"].values()
        if "alias" in block
    ]
    if len(aliases) > 1:
        raise DeviceDatabaseError(f"a {tile['type']} tile has more than one alias")
    return _TileKind(tile_type=tile["type"], alias=aliases[0] if aliases else None)


def _read_feature_bits(root: Path, kind: _TileKind) -> dict[str, frozenset[int]]:
    alias = kind.alias
    tile_type = kind.tile_type if alias is None else alias.tile_type
    bits: defaultdict[str, set[int]] = defaultdict(set)
    for suffix in ("", ".block_ram"):
        path = root / f"segbits_{tile_type.lower()}{suffix}.db"
        for feature, row in _database_rows(path, tile_type=tile_type):
            if alias is None or all(alias.covers(bit) for bit in row.split()):
                name, index = _split_bit(feature)
                bits[name].add(index)
    return {name: frozenset(indices) for name, indices in bits.items()}


def _directions(pip: _PipJson) -> Iterator[tuple[str, str]]:
    yield pip["src_wire"], pip["dst_wire"]
    match pip["is_directional"]:
        case "1":
            return
        case "0":
            yield pip["dst_wire"], pip["src_wire"]
        case other:
            raise DeviceDatabaseError(f"unknown is_directional value {other!r}")


def _read_tile_type(root: Path, kind: _TileKind) -> _TileType:
    name = kind.tile_type
    path = root / f"tile_type_{name}.json"
    data: _TileTypeJson = json.loads(path.read_text(encoding="utf-8"))
    wires = {wire: index for index, wire in enumerate(data["wires"])}
    feature_bits = _read_feature_bits(root, kind)
    pseudo_pips = _read_pseudo_pips(root, tile_type=name)

    def pip_kind(feature: str) -> PipKind:
        if feature in feature_bits:
            return PipKind.PROGRAMMABLE
        return pseudo_pips.get(feature, PipKind.UNDOCUMENTED)

    arcs = tuple(
        _Arc(
            source=wires[source],
            destination=wires[destination],
            feature=f"{destination}.{source}",
            kind=pip_kind(f"{destination}.{source}"),
        )
        for pip in data["pips"].values()
        for source, destination in _directions(pip)
    )
    return _TileType(
        name=name,
        wires=wires,
        arcs=arcs,
        arc_by_wires={(a.source, a.destination): i for i, a in enumerate(arcs)},
        arc_by_feature={a.feature: i for i, a in enumerate(arcs)},
        feature_bits=feature_bits,
    )


class PrjxrayDevice(Device):
    """A 7-series device read from a Project X-Ray database."""

    def __init__(
        self, *, tile_types: dict[_TileKind, _TileType], kinds: dict[str, _TileKind]
    ) -> None:
        self._names = tuple(kinds)
        self._types = tuple(tile_types[kind] for kind in kinds.values())
        self._tiles = {name: index for index, name in enumerate(self._names)}
        self._first_wire = (0, *accumulate(len(t.wires) for t in self._types))
        self._first_pip = (0, *accumulate(len(t.arcs) for t in self._types))

    @classmethod
    def load(cls, root: Path, *, fabric: str) -> Self:
        """Read ``fabric``, such as ``xc7a50t``, from a family directory.

        Several parts share a fabric. ``mapping/devices.yaml`` lists them.
        """
        path = root / fabric / "tilegrid.json"
        grid: dict[str, _TileJson] = json.loads(path.read_text(encoding="utf-8"))
        kinds = {name: _tile_kind(tile) for name, tile in grid.items()}
        tile_types = {kind: _read_tile_type(root, kind) for kind in set(kinds.values())}
        logger.debug("{}: {} tile(s), {} kind(s)", path, len(grid), len(tile_types))
        return cls(tile_types=tile_types, kinds=kinds)

    def tile(self, name: str) -> TileId:
        """Return the tile called ``name``."""
        if name not in self._tiles:
            raise UnknownNameError(f"the device has no tile {name!r}")
        return TileId(self._tiles[name])

    def wire(self, *, tile: TileId, name: str) -> WireId:
        """Return the wire called ``name`` in ``tile``."""
        wires = self._types[tile].wires
        if name not in wires:
            raise UnknownNameError(f"tile {self._names[tile]} has no wire {name!r}")
        return WireId(self._first_wire[tile] + wires[name])

    def pip(self, *, source: WireId, destination: WireId) -> PipId:
        """Return the PIP from ``source`` to ``destination``."""
        tile = TileId(bisect_right(self._first_wire, source) - 1)
        first = self._first_wire[tile]
        arc = self._types[tile].arc_by_wires.get((source - first, destination - first))
        if arc is None:
            raise UnknownNameError(
                f"the device has no PIP from {self._wire_name(source)} "
                f"to {self._wire_name(destination)}"
            )
        return PipId(self._first_pip[tile] + arc)

    def kind(self, pip: PipId) -> PipKind:
        """Return how ``pip`` is configured."""
        _, arc = self._locate_pip(pip)
        return arc.kind

    def feature(self, pip: PipId) -> SetFasmFeature:
        """Return the feature that names ``pip``."""
        tile, arc = self._locate_pip(pip)
        name = f"{self._names[tile]}.{arc.feature}"
        if arc.kind is PipKind.UNDOCUMENTED:
            raise UndocumentedPipError(f"the database has no feature for PIP {name}")
        return SetFasmFeature(name)

    def resolve(self, feature: SetFasmFeature) -> PipId | TileFeature:
        """Return what ``feature`` configures. Every addressed bit must exist."""
        tile_name, _, name = feature.feature.partition(".")
        tile = self.tile(tile_name)
        tile_type = self._types[tile]
        arc = tile_type.arc_by_feature.get(name)
        is_pseudo = arc is not None and tile_type.arcs[arc].kind in (
            PipKind.ALWAYS,
            PipKind.DEFAULT,
            PipKind.HINT,
        )
        known = frozenset({0}) if is_pseudo else tile_type.feature_bits.get(name)
        if known is None:
            raise UnknownNameError(
                f"tile type {tile_type.name} has no feature {name!r} "
                f"(from {feature.feature})"
            )
        first = feature.start or 0
        missing = set(range(first, first + feature.width)) - known
        if missing:
            raise UnknownNameError(
                f"feature {feature.feature} has no bit {min(missing)}"
            )
        if arc is not None:
            return PipId(self._first_pip[tile] + arc)
        return TileFeature(tile=tile, name=name)

    def _locate_pip(self, pip: PipId) -> tuple[TileId, _Arc]:
        tile = TileId(bisect_right(self._first_pip, pip) - 1)
        return tile, self._types[tile].arcs[pip - self._first_pip[tile]]

    def _wire_name(self, wire: WireId) -> str:
        tile = bisect_right(self._first_wire, wire) - 1
        names = tuple(self._types[tile].wires)
        return f"{self._names[tile]}/{names[wire - self._first_wire[tile]]}"
