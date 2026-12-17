"""Compile FASM++ to FASM, and check the placement and routing on the way."""

from collections import defaultdict
from collections.abc import Generator, Iterable
from contextlib import contextmanager
from dataclasses import dataclass

from loguru import logger

from fasm_toolkit.design import Design, Instance, Net, Pin, Pip
from fasm_toolkit.device import Constant, Device, NodeId, PipId, SiteId, TileFeature
from fasm_toolkit.errors import DesignError, Diagnostic, FasmError
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import FasmLine


@dataclass(frozen=True, slots=True)
class _Arc:
    """A PIP and the nodes it joins."""

    pip: Pip
    source: NodeId
    destination: NodeId


class _Compiler:
    def __init__(self, device: Device) -> None:
        self.device = device
        self.diagnostics: list[Diagnostic] = []
        self.sites: dict[str, SiteId] = {}
        self.occupants: dict[SiteId, str] = {}
        self.drivers: dict[NodeId, str] = {}

    def report(self, message: str, *, line: int | None) -> None:
        self.diagnostics.append(Diagnostic(message=message, line=line))

    @contextmanager
    def reporting(self, line: int | None) -> Generator[None]:
        """Turn an error about one statement into a diagnostic."""
        try:
            yield
        except FasmError as exc:
            self.report(str(exc), line=line)

    def place(self, instance: Instance) -> None:
        with self.reporting(instance.line):
            site = self.device.site(instance.site)
            actual = self.device.site_type(site)
            if actual != instance.site_type:
                self.report(
                    f"site {instance.site} is a {actual}, not a {instance.site_type}",
                    line=instance.line,
                )
            if instance.name in self.sites:
                self.report(
                    f"instance {instance.name!r} is placed twice", line=instance.line
                )
            if site in self.occupants:
                self.report(
                    f"site {instance.site} already holds {self.occupants[site]!r}",
                    line=instance.line,
                )
            self.sites[instance.name] = site
            self.occupants[site] = instance.name

    def drive(self, node: NodeId, *, driver: str, line: int | None) -> None:
        if node in self.drivers:
            self.report(
                f"{driver} drives a wire that {self.drivers[node]} already drives",
                line=line,
            )
        self.drivers.setdefault(node, driver)

    def plain_line(self, line: FasmLine) -> FasmLine:
        if line.set_feature is None:
            return line
        with self.reporting(None):
            target = self.device.resolve(line.set_feature)
            if not isinstance(target, TileFeature):
                _, destination = self.device.endpoints(target)
                self.drive(
                    self.device.node(destination),
                    driver=line.set_feature.feature,
                    line=None,
                )
        return line

    def instance_line(self, line: FasmLine, *, instance: Instance) -> FasmLine:
        feature = line.set_feature
        if feature is None or instance.name not in self.sites:
            return line
        with self.reporting(instance.line):
            name = self.device.site_feature(
                site=self.sites[instance.name], name=feature.feature
            )
            placed = feature._replace(feature=name)
            self.device.resolve(placed)
            return line._replace(set_feature=placed)
        return line

    def pin_node(self, pin: Pin) -> NodeId | None:
        if pin.instance not in self.sites:
            self.report(f"no instance is called {pin.instance!r}", line=pin.line)
            return None
        with self.reporting(pin.line):
            wire = self.device.pin(site=self.sites[pin.instance], name=pin.name)
            return self.device.node(wire)
        return None

    def pip_id(self, pip: Pip) -> PipId:
        tile = self.device.tile(pip.tile)
        return self.device.pip(
            source=self.device.wire(tile=tile, name=pip.source),
            destination=self.device.wire(tile=tile, name=pip.destination),
        )

    def switch_on(self, statement: Pip, *, pip: PipId) -> Iterable[FasmLine]:
        through = self.device.site_through(pip)
        if through is not None and through in self.occupants:
            self.report(
                f"PIP {statement} passes through the site of "
                f"{self.occupants[through]!r}",
                line=statement.line,
            )
        return [FasmLine(feature) for feature in self.device.configuration(pip)]

    def net(self, net: Net) -> Iterable[FasmLine]:
        lines = [FasmLine(comment=f" net {net.name}")]
        roots: set[NodeId] = set()
        arcs: list[_Arc] = []
        if isinstance(net.source, Pin):
            root = self.pin_node(net.source)
            if root is not None:
                roots.add(root)
                driver = f'outpin "{net.source.instance}" {net.source.name}'
                self.drive(root, driver=driver, line=net.source.line)
        for statement in net.pips:
            with self.reporting(statement.line):
                pip = self.pip_id(statement)
                source_wire, destination_wire = self.device.endpoints(pip)
                arc = _Arc(
                    pip=statement,
                    source=self.device.node(source_wire),
                    destination=self.device.node(destination_wire),
                )
                arcs.append(arc)
                if isinstance(net.source, Constant) and (
                    self.device.tie_off(source_wire) is net.source
                ):
                    roots.add(arc.source)
                self.drive(
                    arc.destination,
                    driver=f"PIP {statement} of net {net.name!r}",
                    line=statement.line,
                )
                lines.extend(self.switch_on(statement, pip=pip))
        self.check_routing(net, reached=_reachable(roots, arcs), arcs=arcs)
        return lines

    def check_routing(
        self, net: Net, *, reached: set[NodeId], arcs: list[_Arc]
    ) -> None:
        """Report where the net breaks, but not the PIPs beyond each break."""
        driven = {arc.destination for arc in arcs}
        unreached = [arc for arc in arcs if arc.source not in reached]
        breaks = [arc for arc in unreached if arc.source not in driven]
        for arc in breaks or unreached:
            self.report(
                f"net {net.name!r} does not reach PIP {arc.pip}", line=arc.pip.line
            )
        for sink in net.sinks:
            node = self.pin_node(sink)
            if node is not None and node not in reached and node not in driven:
                self.report(
                    f'net {net.name!r} does not reach inpin "{sink.instance}" '
                    f"{sink.name}",
                    line=sink.line,
                )

    def lines(self, item: FasmLine | Instance | Net) -> Iterable[FasmLine]:
        match item:
            case Instance():
                return [self.instance_line(line, instance=item) for line in item.lines]
            case Net():
                return self.net(item)
            case FasmLine():
                return [self.plain_line(item)]


def _reachable(roots: set[NodeId], arcs: list[_Arc]) -> set[NodeId]:
    downhill: defaultdict[NodeId, list[NodeId]] = defaultdict(list)
    for arc in arcs:
        downhill[arc.source].append(arc.destination)
    reached, pending = set(roots), list(roots)
    while pending:
        for node in downhill.get(pending.pop(), ()):
            if node not in reached:
                reached.add(node)
                pending.append(node)
    return reached


def compile_design(design: Design, *, device: Device) -> FasmFile:
    """Return the FASM of ``design``.

    Raises :class:`~fasm_toolkit.DesignError` with every fault: an unknown name, a
    site used twice, a wire with two drivers or a pin that its net does not reach.
    """
    if design.header is not None and design.header.part != device.part:
        raise DesignError(
            (
                Diagnostic(
                    message=f"the design targets {design.header.part}, "
                    f"but the device is {device.part}",
                    line=None,
                ),
            )
        )
    compiler = _Compiler(device)
    for item in design.items:
        if isinstance(item, Instance):
            compiler.place(item)
    lines = tuple(line for item in design.items for line in compiler.lines(item))
    if compiler.diagnostics:
        raise DesignError(tuple(compiler.diagnostics))
    logger.debug("Compiled {} item(s) to {} line(s)", len(design.items), len(lines))
    return FasmFile(lines)
