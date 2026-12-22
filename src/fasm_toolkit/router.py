"""Find routes between the pins of a device."""

from collections.abc import Iterator

from fasm_toolkit import _native
from fasm_toolkit._native import Occupancy
from fasm_toolkit.device import NodeId, PipId

Route = tuple[PipId, ...]
"""PIPs in order from the driver to the sink."""


def find_routes(
    *, source: NodeId, sink: NodeId, occupancy: Occupancy, max_pips: int
) -> Iterator[Route]:
    """Yield every route with the fewest PIPs that takes a net to ``sink``.

    The net is the one that ``source`` drives in ``occupancy``. A route may start
    anywhere that the net already reaches. PIPs that need features in other tiles,
    such as those of a clock network, are left out. Raises
    :class:`~fasm_toolkit.UnroutableError` if no route has ``max_pips`` or fewer.
    """
    return _native.find_routes(
        source=source, sink=sink, occupancy=occupancy, max_pips=max_pips
    )
