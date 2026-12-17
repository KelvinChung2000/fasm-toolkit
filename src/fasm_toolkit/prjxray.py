"""Read a Project X-Ray database as a :class:`~fasm_toolkit.device.Device`."""

import json
import re
from bisect import bisect_right
from collections import defaultdict
from collections.abc import Iterator
from dataclasses import dataclass
from itertools import accumulate
from pathlib import Path
from typing import Literal, NotRequired, Self, TypedDict

import yaml
from loguru import logger

from fasm_toolkit.device import (
    Constant,
    Device,
    NodeId,
    PinDirection,
    PipId,
    PipKind,
    PipName,
    SiteFeature,
    SiteId,
    SitePin,
    TileFeature,
    TileId,
    WireId,
)
from fasm_toolkit.errors import (
    DeviceDatabaseError,
    UndocumentedPipError,
    UnknownNameError,
    UnsupportedSiteError,
)
from fasm_toolkit.model import SetFasmFeature
from fasm_toolkit.series7 import CLOCK_TILES, ROUTE_THROUGHS, SITE_SCOPES, RouteThrough

_WORD_BITS = 32

_PSEUDO_PIP_KINDS = {
    "always": PipKind.ALWAYS,
    "default": PipKind.DEFAULT,
    "hint": PipKind.HINT,
}

_TIE_OFF_PINS = {"HARD0": Constant.GND, "HARD1": Constant.VCC}


class _PipJson(TypedDict):
    src_wire: str
    dst_wire: str
    is_directional: Literal["0", "1"]


class _SitePinJson(TypedDict):
    wire: str
    cap: NotRequired[str]
    res: NotRequired[str]


class _SiteJson(TypedDict):
    prefix: str
    type: str
    x_coord: int
    y_coord: int
    site_pins: dict[str, _SitePinJson | None]


class _TileTypeJson(TypedDict):
    wires: dict[str, object]
    pips: dict[str, _PipJson]
    sites: list[_SiteJson]


class _TileConnectionJson(TypedDict):
    tile_types: tuple[str, str]
    grid_deltas: tuple[int, int]
    wire_pairs: list[tuple[str, str]]


class _AliasJson(TypedDict):
    type: str
    start_offset: int


class _BitsJson(TypedDict):
    words: int
    alias: NotRequired[_AliasJson]


class _TileJson(TypedDict):
    type: str
    bits: dict[str, _BitsJson]
    grid_x: int
    grid_y: int
    sites: dict[str, str]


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
class _LocalSite:
    """A site's prefix and its position inside the tile."""

    prefix: str
    x: int
    y: int


@dataclass(frozen=True, slots=True)
class _LocalPin:
    site: _LocalSite
    name: str
    direction: PinDirection


@dataclass(frozen=True, slots=True)
class _Passage:
    """The site that a PIP passes through."""

    site: _LocalSite
    route: RouteThrough


@dataclass(frozen=True, slots=True)
class _Arc:
    source: int
    destination: int
    feature: str
    kind: PipKind
    passage: _Passage | None


@dataclass(frozen=True, slots=True)
class _TileType:
    name: str
    wires: dict[str, int]
    wire_names: tuple[str, ...]
    arcs: tuple[_Arc, ...]
    arc_by_wires: dict[tuple[int, int], int]
    arc_by_feature: dict[str, int]
    downhill: dict[int, list[int]]
    uphill: dict[int, list[int]]
    feature_bits: dict[str, frozenset[int]]
    pins: dict[_LocalSite, dict[str, int]]
    pins_at: dict[int, list[_LocalPin]]
    tie_offs: dict[int, Constant]


@dataclass(frozen=True, slots=True)
class _Site:
    name: str
    type: str
    tile: TileId
    local: _LocalSite
    x: int
    y: int


@dataclass(frozen=True, slots=True)
class _Link:
    """A wire of the tile at an offset that joins the same node."""

    dx: int
    dy: int
    tile_type: str
    wire: int


_Links = dict[tuple[str, int], list[_Link]]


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


def _pins_by_wire(sites: list[_SiteJson]) -> dict[str, list[tuple[_SiteJson, str]]]:
    pins: defaultdict[str, list[tuple[_SiteJson, str]]] = defaultdict(list)
    for site in sites:
        for name, pin in site["site_pins"].items():
            if pin is not None:
                pins[pin["wire"]].append((site, name))
    return pins


def _local_site(site: _SiteJson) -> _LocalSite:
    return _LocalSite(prefix=site["prefix"], x=site["x_coord"], y=site["y_coord"])


def _pin_direction(pin: _SitePinJson) -> PinDirection:
    """Only an input has a load capacitance, and only an output a resistance."""
    match "cap" in pin, "res" in pin:
        case True, False:
            return PinDirection.INPUT
        case False, True:
            return PinDirection.OUTPUT
        case _:
            raise DeviceDatabaseError(
                f"the pin at wire {pin['wire']} needs either a cap or a res value"
            )


def _site_position(name: str) -> tuple[str, int, int]:
    prefix, _, position = name.rpartition("_X")
    x, _, y = position.partition("Y")
    return prefix, int(x), int(y)


def _tile_sites(tile: TileId, sites: dict[str, str]) -> Iterator[_Site]:
    """Yield the sites of a tile. Local positions count from the lowest site."""
    positions = {name: _site_position(name) for name in sites}
    for name, (prefix, x, y) in positions.items():
        peers = [(px, py) for p, px, py in positions.values() if p == prefix]
        yield _Site(
            name=name,
            type=sites[name],
            tile=tile,
            local=_LocalSite(
                prefix=prefix,
                x=x - min(px for px, _ in peers),
                y=y - min(py for _, py in peers),
            ),
            x=x,
            y=y,
        )


def _read_links(path: Path, wires: dict[str, dict[str, int]]) -> _Links:
    connections: list[_TileConnectionJson] = json.loads(
        path.read_text(encoding="utf-8")
    )
    links: defaultdict[tuple[str, int], list[_Link]] = defaultdict(list)
    for connection in connections:
        first, second = connection["tile_types"]
        if first not in wires or second not in wires:
            continue
        dx, dy = connection["grid_deltas"]
        for first_name, second_name in connection["wire_pairs"]:
            a, b = wires[first][first_name], wires[second][second_name]
            links[first, a].append(_Link(dx=dx, dy=dy, tile_type=second, wire=b))
            links[second, b].append(_Link(dx=-dx, dy=-dy, tile_type=first, wire=a))
    return dict(links)


def _part_fabric(root: Path, *, part: str) -> str:
    """Return the fabric of ``part`` from the mapping files of the database."""

    def read(name: str) -> dict[str, dict[str, str]]:
        return yaml.safe_load((root / "mapping" / name).read_text(encoding="utf-8"))

    parts = read("parts.yaml")
    if part not in parts:
        raise UnknownNameError(f"{root} has no part {part!r}")
    return read("devices.yaml")[parts[part]["device"]]["fabric"]


def _read_tile_type(root: Path, kind: _TileKind) -> _TileType:
    name = kind.tile_type
    path = root / f"tile_type_{name}.json"
    data: _TileTypeJson = json.loads(path.read_text(encoding="utf-8"))
    pins_by_wire = _pins_by_wire(data["sites"])
    wires = {wire: index for index, wire in enumerate(data["wires"])}
    feature_bits = _read_feature_bits(root, kind)
    pseudo_pips = _read_pseudo_pips(root, tile_type=name)

    def pip_kind(feature: str) -> PipKind:
        if feature in feature_bits:
            return PipKind.PROGRAMMABLE
        return pseudo_pips.get(feature, PipKind.UNDOCUMENTED)

    def passage(source: str, destination: str) -> _Passage | None:
        for site, entry in pins_by_wire.get(source, ()):
            for other, leave in pins_by_wire.get(destination, ()):
                if site is other:
                    route = RouteThrough(site["type"], source=entry, destination=leave)
                    return _Passage(site=_local_site(site), route=route)
        return None

    arcs = tuple(
        _Arc(
            source=wires[source],
            destination=wires[destination],
            feature=f"{destination}.{source}",
            kind=pip_kind(f"{destination}.{source}"),
            passage=passage(source, destination),
        )
        for pip in data["pips"].values()
        for source, destination in _directions(pip)
    )
    pins_at: defaultdict[int, list[_LocalPin]] = defaultdict(list)
    for site in data["sites"]:
        for pin_name, pin in site["site_pins"].items():
            if pin is not None:
                pins_at[wires[pin["wire"]]].append(
                    _LocalPin(
                        site=_local_site(site),
                        name=pin_name,
                        direction=_pin_direction(pin),
                    )
                )
    downhill: defaultdict[int, list[int]] = defaultdict(list)
    uphill: defaultdict[int, list[int]] = defaultdict(list)
    for index, arc in enumerate(arcs):
        downhill[arc.source].append(index)
        uphill[arc.destination].append(index)
    return _TileType(
        name=name,
        wires=wires,
        wire_names=tuple(wires),
        arcs=arcs,
        arc_by_wires={(a.source, a.destination): i for i, a in enumerate(arcs)},
        arc_by_feature={a.feature: i for i, a in enumerate(arcs)},
        downhill=dict(downhill),
        uphill=dict(uphill),
        feature_bits=feature_bits,
        pins={
            _local_site(site): {
                name: wires[pin["wire"]]
                for name, pin in site["site_pins"].items()
                if pin is not None
            }
            for site in data["sites"]
        },
        pins_at=dict(pins_at),
        tie_offs={
            wires[wire]: _TIE_OFF_PINS[name]
            for wire, pins in pins_by_wire.items()
            for site, name in pins
            if site["type"] == "TIEOFF"
        },
    )


class PrjxrayDevice(Device):
    """A 7-series device read from a Project X-Ray database."""

    def __init__(
        self,
        *,
        part: str,
        grid: dict[str, _TileJson],
        tile_types: dict[_TileKind, _TileType],
        links: _Links,
    ) -> None:
        self._part = part
        self._names = tuple(grid)
        self._types = tuple(tile_types[_tile_kind(tile)] for tile in grid.values())
        self._tiles = {name: index for index, name in enumerate(self._names)}
        self._first_wire = (0, *accumulate(len(t.wires) for t in self._types))
        self._first_pip = (0, *accumulate(len(t.arcs) for t in self._types))
        self._positions = tuple((t["grid_x"], t["grid_y"]) for t in grid.values())
        self._tile_at = {xy: index for index, xy in enumerate(self._positions)}
        self._links = links
        self._nodes: dict[WireId, NodeId] = {}
        self._sites = tuple(
            site
            for index, tile in enumerate(grid.values())
            for site in _tile_sites(TileId(index), tile["sites"])
        )
        self._site_names = {s.name: SiteId(i) for i, s in enumerate(self._sites)}
        self._local_sites = {
            (site.tile, site.local): SiteId(index)
            for index, site in enumerate(self._sites)
        }
        self._site_prefixes = {
            self._site_prefix(site, site_type=site.type): SiteId(index)
            for index, site in enumerate(self._sites)
            if site.type in SITE_SCOPES
        }

    @classmethod
    def load(cls, root: Path, *, part: str) -> Self:
        """Read ``part``, such as ``xc7a35tcsg324-1``, from a family directory."""
        fabric = root / _part_fabric(root, part=part)
        grid: dict[str, _TileJson] = json.loads(
            (fabric / "tilegrid.json").read_text(encoding="utf-8")
        )
        kinds = {_tile_kind(tile) for tile in grid.values()}
        tile_types = {kind: _read_tile_type(root, kind) for kind in kinds}
        wires = {kind.tile_type: t.wires for kind, t in tile_types.items()}
        links = _read_links(fabric / "tileconn.json", wires)
        logger.debug("{}: {} tile(s), {} kind(s)", fabric, len(grid), len(tile_types))
        return cls(part=part, grid=grid, tile_types=tile_types, links=links)

    @property
    def part(self) -> str:
        """The part, such as ``xc7a35tcsg324-1``."""
        return self._part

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
        tile, _ = self._locate_wire(source)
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

    def endpoints(self, pip: PipId) -> tuple[WireId, WireId]:
        """Return the source and destination of ``pip``."""
        tile, arc = self._locate_pip(pip)
        first = self._first_wire[tile]
        return WireId(first + arc.source), WireId(first + arc.destination)

    def node(self, wire: WireId) -> NodeId:
        """Return the node of ``wire``. Wires joined across tiles share a node."""
        if wire not in self._nodes:
            members = self._node_wires(wire)
            self._nodes.update(dict.fromkeys(members, NodeId(min(members))))
        return self._nodes[wire]

    def downhill(self, node: NodeId) -> tuple[PipId, ...]:
        """Return the PIPs that ``node`` can drive, in every tile it crosses."""
        return tuple(
            PipId(self._first_pip[tile] + arc)
            for tile, local in self._node_places(node)
            for arc in self._types[tile].downhill.get(local, ())
        )

    def uphill(self, node: NodeId) -> tuple[PipId, ...]:
        """Return the PIPs that can drive ``node``, in every tile it crosses."""
        return tuple(
            PipId(self._first_pip[tile] + arc)
            for tile, local in self._node_places(node)
            for arc in self._types[tile].uphill.get(local, ())
        )

    def pip_name(self, pip: PipId) -> PipName:
        """Return the tile and wires that name ``pip``."""
        tile, arc = self._locate_pip(pip)
        wires = self._types[tile].wire_names
        return PipName(
            tile=self._names[tile],
            source=wires[arc.source],
            destination=wires[arc.destination],
        )

    def pins(self, node: NodeId) -> tuple[SitePin, ...]:
        """Return the site pins on ``node``."""
        return tuple(
            SitePin(
                site=self._local_sites[tile, pin.site],
                name=pin.name,
                direction=pin.direction,
            )
            for tile, local in self._node_places(node)
            for pin in self._types[tile].pins_at.get(local, ())
        )

    def tie_off(self, wire: WireId) -> Constant | None:
        """Return the constant that a tie-off site drives onto ``wire``, if any."""
        tile, local = self._locate_wire(wire)
        return self._types[tile].tie_offs.get(local)

    def site(self, name: str) -> SiteId:
        """Return the site called ``name``, such as ``SLICE_X64Y50``."""
        if name not in self._site_names:
            raise UnknownNameError(f"the device has no site {name!r}")
        return self._site_names[name]

    def site_name(self, site: SiteId) -> str:
        """Return the name of ``site``, such as ``SLICE_X64Y50``."""
        return self._sites[site].name

    def site_type(self, site: SiteId) -> str:
        """Return the type of ``site``, such as ``SLICEM``."""
        return self._sites[site].type

    def pin(self, *, site: SiteId, name: str) -> WireId:
        """Return the wire at the pin called ``name`` of ``site``."""
        placed = self._sites[site]
        pins = self._types[placed.tile].pins[placed.local]
        if name not in pins:
            raise UnknownNameError(f"site {placed.name} has no routable pin {name!r}")
        return WireId(self._first_wire[placed.tile] + pins[name])

    def site_feature(self, *, site: SiteId, name: str) -> str:
        """Return the full name of the feature that ``site`` calls ``name``."""
        placed = self._sites[site]
        return self._scoped(placed, site_type=placed.type, name=name)

    def find_site_feature(self, name: str) -> SiteFeature | None:
        """Return the site feature with the full name ``name``, if a site has it."""
        for match in re.finditer(r"\.", name):
            site = self._site_prefixes.get(name[: match.start()])
            if site is not None:
                return SiteFeature(site=site, name=name[match.end() :])
        return None

    def site_through(self, pip: PipId) -> SiteId | None:
        """Return the site that ``pip`` passes through, if any."""
        tile, arc = self._locate_pip(pip)
        if arc.passage is None:
            return None
        return self._local_sites[tile, arc.passage.site]

    def is_clock_pip(self, pip: PipId) -> bool:
        """Return whether ``pip`` may need more than its ``configuration``."""
        tile, _ = self._locate_pip(pip)
        return self._types[tile].name.startswith(CLOCK_TILES)

    def configuration(self, pip: PipId) -> tuple[SetFasmFeature, ...]:
        """Return the features that switch ``pip`` on."""
        _, arc = self._locate_pip(pip)
        through = self.site_through(pip)
        if arc.passage is None or through is None:
            return (self.feature(pip),)
        site, route = self._sites[through], arc.passage.route
        if route not in ROUTE_THROUGHS:
            raise UnsupportedSiteError(
                f"no configuration is known for a route through {route.site_type} "
                f"{site.name} from {route.source} to {route.destination}"
            )
        return tuple(
            SetFasmFeature(self._scoped(site, site_type=site_type, name=name))
            for site_type, name in ROUTE_THROUGHS[route]
        )

    def _scoped(self, site: _Site, *, site_type: str, name: str) -> str:
        if site_type not in SITE_SCOPES:
            raise UnsupportedSiteError(
                f"the feature prefix of {site_type} sites such as {site.name} is not "
                "known. Write the features with their full names outside the instance"
            )
        return f"{self._site_prefix(site, site_type=site_type)}.{name}"

    def _site_prefix(self, site: _Site, *, site_type: str) -> str:
        prefix = SITE_SCOPES[site_type].prefix(x=site.x, y=site.y)
        return f"{self._names[site.tile]}.{prefix}"

    def _node_wires(self, wire: WireId) -> set[WireId]:
        members, pending = {wire}, [wire]
        while pending:
            tile, local = self._locate_wire(pending.pop())
            x, y = self._positions[tile]
            for link in self._links.get((self._types[tile].name, local), ()):
                other = self._tile_at.get((x + link.dx, y + link.dy))
                if other is None or self._types[other].name != link.tile_type:
                    continue
                joined = WireId(self._first_wire[other] + link.wire)
                if joined not in members:
                    members.add(joined)
                    pending.append(joined)
        return members

    def _node_places(self, node: NodeId) -> Iterator[tuple[TileId, int]]:
        return map(self._locate_wire, sorted(self._node_wires(WireId(node))))

    def _locate_wire(self, wire: WireId) -> tuple[TileId, int]:
        tile = TileId(bisect_right(self._first_wire, wire) - 1)
        return tile, wire - self._first_wire[tile]

    def _locate_pip(self, pip: PipId) -> tuple[TileId, _Arc]:
        tile = TileId(bisect_right(self._first_pip, pip) - 1)
        return tile, self._types[tile].arcs[pip - self._first_pip[tile]]

    def _wire_name(self, wire: WireId) -> str:
        tile, local = self._locate_wire(wire)
        return f"{self._names[tile]}/{self._types[tile].wire_names[local]}"
