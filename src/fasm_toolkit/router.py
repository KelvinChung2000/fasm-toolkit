"""Find routes between the pins of a device."""

from collections.abc import Callable, Iterator

from fasm_toolkit.compiler import Occupancy
from fasm_toolkit.device import Device, NodeId, PipId
from fasm_toolkit.errors import UnroutableError

Route = tuple[PipId, ...]
"""PIPs in order from the driver to the sink."""


class _Wave:
    """A breadth-first search from one end of a route."""

    def __init__(
        self,
        start: set[NodeId],
        *,
        device: Device,
        onward: Callable[[NodeId], tuple[PipId, ...]],
        far_end: int,
    ) -> None:
        self.device = device
        self.onward = onward
        self.far_end = far_end
        self.depth = 0
        self.front = sorted(start)
        self.distance = dict.fromkeys(self.front, 0)

    def steps(self, node: NodeId) -> Iterator[tuple[PipId, NodeId]]:
        for pip in self.onward(node):
            yield pip, self.device.node(self.device.endpoints(pip)[self.far_end])

    def advance(self, usable: Callable[[PipId], bool]) -> None:
        """Visit every node that is one usable PIP further away."""
        self.depth += 1
        front = []
        for node in self.front:
            for pip, other in self.steps(node):
                if other not in self.distance and usable(pip):
                    self.distance[other] = self.depth
                    front.append(other)
        self.front = front


def find_routes(
    *, source: NodeId, sink: NodeId, occupancy: Occupancy, max_pips: int
) -> Iterator[Route]:
    """Yield every route with the fewest PIPs that takes a net to ``sink``.

    The net is the one that ``source`` drives in ``occupancy``. A route may start
    anywhere that the net already reaches. Clock tiles are left out. Raises
    :class:`~fasm_toolkit.UnroutableError` if no route has ``max_pips`` or fewer.
    """
    device = occupancy.device
    start = occupancy.reached.get(source, {source})
    if sink in start:
        raise UnroutableError("the net already reaches the sink")
    if sink in occupancy.drivers:
        raise UnroutableError(f"{occupancy.drivers[sink]} already drives the sink")

    def usable(pip: PipId) -> bool:
        return not device.is_clock_pip(pip) and occupancy.is_free(pip)

    down = _Wave(start, device=device, onward=device.downhill, far_end=1)
    up = _Wave({sink}, device=device, onward=device.uphill, far_end=0)
    meeting: list[NodeId] = []
    while not meeting:
        if down.depth + up.depth == max_pips or not (down.front and up.front):
            raise UnroutableError(
                f"no route outside the clock network has {max_pips} PIPs or fewer"
            )
        near, far = (down, up) if len(down.front) <= len(up.front) else (up, down)
        near.advance(usable)
        meeting = [node for node in near.front if node in far.distance]

    def retrace(
        node: NodeId,
        *,
        wave: _Wave,
        back: Callable[[NodeId], Iterator[tuple[PipId, NodeId]]],
    ) -> Iterator[Route]:
        """Yield the PIPs from ``node`` to the start of ``wave``."""
        if wave.distance[node] == 0:
            yield ()
            return
        for pip, other in back(node):
            if wave.distance.get(other) == wave.distance[node] - 1 and usable(pip):
                for rest in retrace(other, wave=wave, back=back):
                    yield (pip, *rest)

    for node in meeting:
        for head in retrace(node, wave=down, back=up.steps):
            for tail in retrace(node, wave=up, back=down.steps):
                yield (*reversed(head), *tail)
