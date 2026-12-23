"""Compile FASM++ to FASM, and check the placement and routing on the way.

The native extension compiles. Only the fault types are defined here.
"""

from collections.abc import Sequence
from dataclasses import dataclass
from pathlib import Path

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit._native import Device, Occupancy
from fasm_toolkit.design import Design, Version
from fasm_toolkit.device import PipName
from fasm_toolkit.errors import FasmError
from fasm_toolkit.file import FasmFile


def _place(file: Path | None, line: int | None) -> str:
    """Return the name of a line. The main file has no name."""
    if file is None:
        return f"line {line}"
    return str(file) if line is None else f"line {line} of {file}"


@dataclass(frozen=True, slots=True)
class Via:
    """The ``inst`` statement of a copy. ``file`` is None if it is the main one."""

    copy: str
    line: int | None
    file: Path | None = None

    def __str__(self) -> str:
        """Return the name of the copy and its line, such as ``inst u on line 9``."""
        copy = f"inst {self.copy}"
        return (
            copy if self.line is None else f"{copy} on {_place(self.file, self.line)}"
        )


@dataclass(frozen=True, slots=True)
class Diagnostic:
    """One fault in a design. ``line`` is None if only the feature is known.

    ``code`` is one word for its kind, such as ``second-driver``. Any one of
    ``suggestions`` joins the net at this fault, in a file of ``version``. ``file`` is
    None for the main file. ``via`` has the copies around the line, the inner one first.
    """

    message: str
    line: int | None
    code: str
    suggestions: tuple[PipName, ...] = ()
    file: Path | None = None
    via: tuple[Via, ...] = ()
    version: Version = Version.V2

    @property
    def via_text(self) -> str:
        """The copies in brackets with a space before, or nothing."""
        return f" (via {', '.join(map(str, self.via))})" if self.via else ""

    @property
    def location(self) -> str | None:
        """Where the fault is, such as ``line 7 (via inst u on line 9)``."""
        if self.file is None and self.line is None:
            return None
        return _place(self.file, self.line) + self.via_text

    def __str__(self) -> str:
        """Return the message, then the suggested PIPs."""
        if not self.suggestions:
            return self.message
        pips = " or ".join(
            f"pip {pip if self.version is Version.V1 else pip.path}"
            for pip in self.suggestions
        )
        return f"{self.message}. To connect it, add {pips}"


class DesignError(FasmError):
    """Raised when a FASM++ design does not compile. Lists every fault found."""

    def __init__(self, diagnostics: tuple[Diagnostic, ...]) -> None:
        self.diagnostics = diagnostics
        super().__init__(
            "\n".join(
                str(d) if d.location is None else f"{d.location}: {d}"
                for d in diagnostics
            )
        )


def occupy(design: Design, *, device: Device) -> Occupancy:
    """Return what ``design`` uses of ``device``. Its nets may be incomplete.

    Raises :class:`DesignError` with every other fault.
    """
    return _native.occupy(design, device=device)


def elaborate_design(design: Design, *, device: Device) -> Design:
    """Return ``design`` with its copies and its imported files written out.

    With a copy or an ``import`` at the top level, the result has no ``reserve``.
    Raises :class:`DesignError` with every name, site and wire that a copy cannot have,
    and with every other fault if a ``reserve`` is left out.
    """
    return _native.elaborate(design, device=device)


def route_design(design: Design, *, device: Device, nets: Sequence[str] = ()) -> Design:
    """Return ``design`` with a path in the place of each gap.

    ``nets`` has patterns for the nets to fill, with ``*`` for any text. No net moves
    to make room, and no imported file changes. Raises :class:`DesignError` with each
    gap that has no free path or is in an imported file.
    """
    return _native.route(design, device=device, nets=nets)


def upgrade_design(design: Design, *, device: Device) -> Design:
    """Return the FASM++ 2 form of ``design``, which compiles to the same bits.

    The paths of a net become routes, and lines of an instance become settings. An
    imported file stays as it is.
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
