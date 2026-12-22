"""Compile FASM++ to FASM, and check the placement and routing on the way.

The native extension compiles. Only the fault types are defined here.
"""

from dataclasses import dataclass

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit._native import Device, Occupancy
from fasm_toolkit.design import Design
from fasm_toolkit.device import PipName
from fasm_toolkit.errors import FasmError
from fasm_toolkit.file import FasmFile


@dataclass(frozen=True, slots=True)
class Diagnostic:
    """One fault in a design. ``line`` is None if only the feature is known.

    ``code`` is one word for the kind of fault, such as ``second-driver``.
    Adding any one of ``suggestions`` to the net joins it at this fault.
    """

    message: str
    line: int | None
    code: str
    suggestions: tuple[PipName, ...] = ()

    def __str__(self) -> str:
        """Return the message, then the suggested PIPs."""
        if not self.suggestions:
            return self.message
        pips = " or ".join(f"pip {pip}" for pip in self.suggestions)
        return f"{self.message}. To connect it, add {pips}"


class DesignError(FasmError):
    """Raised when a FASM++ design does not compile. Lists every fault found."""

    def __init__(self, diagnostics: tuple[Diagnostic, ...]) -> None:
        self.diagnostics = diagnostics
        super().__init__(
            "\n".join(
                str(d) if d.line is None else f"line {d.line}: {d}" for d in diagnostics
            )
        )


def occupy(design: Design, *, device: Device) -> Occupancy:
    """Return what ``design`` uses of ``device``. Its nets may be incomplete.

    Raises :class:`DesignError` with every other fault.
    """
    return _native.occupy(design, device=device)


def upgrade_design(design: Design, *, device: Device) -> Design:
    """Return the FASM++ 2 form of ``design``, which compiles to the same bits.

    The paths of a net become routes, and lines of an instance become settings.
    Raises :class:`DesignError` with every fault by the rules of version 2.
    """
    return _native.upgrade(design, device=device)


def compile_design(design: Design, *, device: Device) -> FasmFile:
    """Return the FASM of ``design``.

    The FASM of version 2 starts with the annotation ``part``. Raises
    :class:`DesignError` with every fault, such as an unknown name, a site used
    twice, a wire with two drivers or a pin that its net does not reach.
    """
    lines = _native.compile_design(design, device=device)
    logger.debug("Compiled {} item(s) to {} line(s)", len(design.items), len(lines))
    return FasmFile(lines)
