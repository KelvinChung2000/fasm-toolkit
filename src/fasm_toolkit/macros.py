"""Describe the macros of a design to synthesis and to place and route."""

from enum import Enum, auto

from fasm_toolkit import _native
from fasm_toolkit._native import Device
from fasm_toolkit.design import Design
from fasm_toolkit.device import Footprint, SiteId


class Hdl(Enum):
    """A language that :func:`stub` can write."""

    VERILOG = auto()
    VHDL = auto()
    """VHDL-93 or later."""


def anchors(name: str, design: Design, *, device: Device) -> tuple[SiteId, ...]:
    """Return the sites where the anchor of macro ``name`` can be, sorted.

    Each site, wire and port that the macro names is there at its new place. PIPs are
    not compared, so :func:`footprint` can still find a fault. Raises
    :class:`~fasm_toolkit.DesignError` if the macro is faulty where it is written.
    """
    return _native.anchors(name, design, device=device)


def footprint(
    name: str, design: Design, *, anchor: SiteId, device: Device
) -> Footprint:
    """Return what macro ``name`` uses of ``device`` when its anchor is at ``anchor``.

    Raises :class:`~fasm_toolkit.DesignError` with every fault of such a copy, except
    for an input port that no net reaches.
    """
    return _native.footprint(name, design, anchor=anchor, device=device)


def stub(design: Design, *, device: Device, hdl: Hdl) -> str:
    """Return one black box in ``hdl`` for each macro of ``design``.

    A black box has the name and the ports of its macro. The ports ``a[0]`` to
    ``a[3]`` are the bus ``a``. Raises :class:`~fasm_toolkit.DesignError` for a macro
    that cannot be a black box, such as one with a bus that lacks a bit.
    """
    return _native.stub(design, device=device, hdl=hdl)
