"""Lift the FASM that nextpnr writes to a FASM++ design."""

from collections.abc import Iterable

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit._native import PrjxrayDevice
from fasm_toolkit.design import Design, Net
from fasm_toolkit.model import FasmLine


def lift_design(
    file: Iterable[FasmLine], *, device: PrjxrayDevice, name: str
) -> Design:
    """Return the FASM++ design ``name`` that compiles to the bits of ``file``.

    nextpnr's ``# routing for net`` comments name the nets. A net that passes
    through a LUT becomes one net per driver, called ``net@site.pin``.
    """
    design, undriven = _native.lift(file, device=device, name=name)
    for net, pips in undriven:
        logger.warning("net {!r}: {} PIP(s) have no driver", net, pips)
    nets = sum(isinstance(item, Net) for item in design.items)
    logger.info("Lifted {} net(s)", nets)
    return design
