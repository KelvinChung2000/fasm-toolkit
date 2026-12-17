"""Lift the FASM that nextpnr writes to FASM++."""

from collections import defaultdict
from collections.abc import Iterable, Iterator
from dataclasses import dataclass

from loguru import logger

from fasm_toolkit.design import Design, Header, Instance, Net, Pin, Pip
from fasm_toolkit.device import (
    Constant,
    Device,
    NodeId,
    PinDirection,
    PipId,
    PipKind,
    SiteId,
    SitePin,
    TileFeature,
)
from fasm_toolkit.errors import FasmValidationError, UnsupportedSiteError
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import FasmLine

_NET_COMMENT = " routing for net "


@dataclass(frozen=True, slots=True)
class _Piece:
    """PIPs that one driver reaches. ``nodes`` starts at the driver."""

    source: SitePin | Constant | None
    nodes: tuple[NodeId, ...]
    pips: tuple[PipId, ...]


class _Lifter:
    def __init__(self, device: Device) -> None:
        self.device = device
        self.features: defaultdict[SiteId, list[FasmLine]] = defaultdict(list)
        self.plain: list[FasmLine] = []
        self.nets: list[Net] = []
        self.used: set[SiteId] = set()

    def place(self, line: FasmLine) -> None:
        """Give a feature to the site that it configures, if one does."""
        assert line.set_feature is not None
        found = self.device.find_site_feature(line.set_feature.feature)
        if found is None:
            self.plain.append(line)
            return
        feature = line.set_feature._replace(feature=found.name)
        self.features[found.site].append(line._replace(set_feature=feature))

    def ends(self, pip: PipId) -> tuple[NodeId, NodeId]:
        source, destination = self.device.endpoints(pip)
        return self.device.node(source), self.device.node(destination)

    def through_pips(
        self, pips: Iterable[PipId], *, features: dict[str, FasmLine]
    ) -> Iterator[PipId]:
        """Yield the PIPs through sites that ``features`` switch on, and use them up."""
        nodes = {node for pip in pips for node in self.ends(pip)} if features else set()
        near = {
            pip
            for node in nodes
            for pip in (*self.device.uphill(node), *self.device.downhill(node))
            if self.device.site_through(pip) is not None
        }
        for pip in sorted(near):
            try:
                needed = {f.feature for f in self.device.configuration(pip)}
            except UnsupportedSiteError:
                continue
            if needed <= features.keys():
                for name in needed:
                    del features[name]
                yield pip

    def only_way_in(self, node: NodeId) -> PipId | None:
        """Return the PIP without bits that must drive ``node``, if there is one."""
        uphill = self.device.uphill(node)
        kinds = [self.device.kind(pip) for pip in uphill]
        if kinds.count(PipKind.DEFAULT) == 1:
            return uphill[kinds.index(PipKind.DEFAULT)]
        return uphill[0] if kinds == [PipKind.ALWAYS] else None

    def driver(self, node: NodeId) -> SitePin | Constant | None:
        """Return the pin or constant on ``node`` that drives it, if there is one."""
        pins = [
            pin
            for pin in self.device.pins(node)
            if pin.direction is PinDirection.OUTPUT
        ]
        if len(pins) != 1:
            return None
        wire = self.device.pin(site=pins[0].site, name=pins[0].name)
        return self.device.tie_off(wire) or pins[0]

    def completed(self, pips: Iterable[PipId]) -> list[PipId]:
        """Return ``pips`` and the PIPs without bits between them and their drivers.

        nextpnr leaves such PIPs out where a net starts.
        """
        result = list(pips)
        driven = {self.ends(pip)[1] for pip in result}
        pending = list(result)
        while pending:
            node, _ = self.ends(pending.pop())
            if node in driven or self.driver(node) is not None:
                continue
            way_in = self.only_way_in(node)
            if way_in is not None:
                driven.add(node)
                result.append(way_in)
                pending.append(way_in)
        return result

    def pieces(self, pips: Iterable[PipId]) -> Iterator[_Piece]:
        """Split ``pips`` into one piece per driver, in order from the driver."""
        downhill: defaultdict[NodeId, list[PipId]] = defaultdict(list)
        driven: set[NodeId] = set()
        for pip in pips:
            source, destination = self.ends(pip)
            downhill[source].append(pip)
            driven.add(destination)
        for root in [node for node in downhill if node not in driven]:
            nodes: list[NodeId] = []
            reached: list[PipId] = []
            pending = [root]
            while pending:
                node = pending.pop()
                nodes.append(node)
                for pip in reversed(downhill.pop(node, [])):
                    pending.append(self.ends(pip)[1])
                    reached.append(pip)
            yield _Piece(
                source=self.driver(root), nodes=tuple(nodes), pips=tuple(reached)
            )
        loops = tuple(pip for group in downhill.values() for pip in group)
        if loops:
            yield _Piece(source=None, nodes=(), pips=loops)

    def pin(self, pin: SitePin) -> Pin:
        self.used.add(pin.site)
        return Pin(instance=self.device.site_name(pin.site), name=pin.name)

    def net(self, name: str, lines: Iterable[FasmLine]) -> None:
        """Lift one routing group to a net for each of its drivers."""
        pips: list[PipId] = []
        others: dict[str, FasmLine] = {}
        for line in lines:
            assert line.set_feature is not None
            target = self.device.resolve(line.set_feature)
            if isinstance(target, TileFeature):
                others[line.set_feature.feature] = line
            else:
                pips.append(target)
        pips.extend(self.through_pips(tuple(pips), features=others))
        for line in others.values():
            self.place(line)
        through = {self.device.site_through(pip) for pip in pips}
        pieces: dict[SitePin | Constant, list[_Piece]] = {}
        for piece in self.pieces(self.completed(pips)):
            if piece.source is None:
                logger.warning(
                    "net {!r}: {} PIP(s) have no driver", name, len(piece.pips)
                )
                for pip in piece.pips:
                    self.plain.extend(map(FasmLine, self.device.configuration(pip)))
            else:
                pieces.setdefault(piece.source, []).append(piece)
        for source, group in pieces.items():
            sinks = tuple(
                self.pin(pin)
                for piece in group
                for node in piece.nodes
                for pin in self.device.pins(node)
                if pin.direction is PinDirection.INPUT and pin.site not in through
            )
            self.nets.append(
                Net(
                    name=name if len(pieces) == 1 else f"{name}@{self.label(source)}",
                    source=source if isinstance(source, Constant) else self.pin(source),
                    sinks=sinks,
                    pips=tuple(
                        Pip(tile=n.tile, source=n.source, destination=n.destination)
                        for piece in group
                        for n in map(self.device.pip_name, piece.pips)
                    ),
                )
            )

    def label(self, source: SitePin | Constant) -> str:
        if isinstance(source, Constant):
            return source.value
        return f"{self.device.site_name(source.site)}.{source.name}"

    def instances(self) -> Iterator[Instance]:
        for site in sorted(self.used | self.features.keys()):
            name = self.device.site_name(site)
            yield Instance(
                name=name,
                site_type=self.device.site_type(site),
                site=name,
                lines=tuple(self.features.get(site, ())),
            )


def lift_design(file: FasmFile, *, device: Device, name: str) -> Design:
    """Return the FASM++ design ``name`` that compiles to the bits of ``file``.

    nextpnr's ``# routing for net`` comments name the nets. A net that passes
    through a LUT becomes one net per driver, called ``net@site.pin``.
    """
    lifter = _Lifter(device)
    groups: list[tuple[str, list[FasmLine]]] = []
    for line in file:
        if line.comment is not None and line.comment.startswith(_NET_COMMENT):
            groups.append((line.comment.removeprefix(_NET_COMMENT), []))
        elif line.set_feature is not None and groups:
            groups[-1][1].append(line)
        elif line.set_feature is not None:
            lifter.place(line)
    if not groups:
        raise FasmValidationError(
            f"no '#{_NET_COMMENT}' comment names a net. Pass FASM that nextpnr wrote"
        )
    for net, lines in groups:
        lifter.net(net, lines)
    logger.info("Lifted {} net(s)", len(lifter.nets))
    return Design(
        header=Header(name=name, part=device.part),
        items=(*lifter.instances(), *lifter.plain, *lifter.nets),
    )
