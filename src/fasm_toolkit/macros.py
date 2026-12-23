"""Try the macros of a FASM++ version 2 file on a device, and describe them to HDL.

A macro is named by an expression of the language, such as ``column<stage, 4>``. It must
have one parameter, a ``Bel``.
"""

from collections.abc import Sequence
from enum import Enum, auto
from pathlib import Path

from fasm_toolkit import _native
from fasm_toolkit._native import Device
from fasm_toolkit.device import Footprint, SiteId


class Hdl(Enum):
    """A language that :func:`stub` can write."""

    VERILOG = auto()
    VHDL = auto()
    """VHDL-93 or later."""


def anchors(macro: str, path: Path, *, device: Device) -> tuple[SiteId, ...]:
    """Return the Bels where ``macro`` of the file ``path`` has no fault, sorted.

    A gap does not leave a Bel out. Raises :class:`~fasm_toolkit.DesignError` if the
    macro fits at no Bel, with the faults that the most Bels have.
    """
    return _native.anchors(macro, path, device=device)


def footprint(macro: str, path: Path, *, bel: SiteId, device: Device) -> Footprint:
    """Return what ``macro`` of the file ``path`` uses of ``device`` at ``bel``.

    Raises :class:`~fasm_toolkit.DesignError` with every fault there. A gap is one too.
    """
    return _native.footprint(macro, path, bel=bel, device=device)


def stub(path: Path, macros: Sequence[str], *, device: Device, hdl: Hdl) -> str:
    """Return one black box in ``hdl`` for each of ``macros`` of the file ``path``.

    ``column<stage, 4>`` gives ``column_stage_4``. Its ports are the names in the body
    for a pin or a wire that a net outside can join. ``a[0]`` to ``a[3]`` are the bus
    ``a``. Raises :class:`~fasm_toolkit.DesignError` if a macro fits at no Bel.
    """
    return _native.stub(path, macros, device=device, hdl=hdl)
