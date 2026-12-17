"""FASM++, a superset of FASM that describes placed and routed designs.

The native extension parses and writes the text. These classes hold the result.
"""

from dataclasses import dataclass, field
from pathlib import Path

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit.device import Constant, PipName
from fasm_toolkit.model import FasmLine


@dataclass(frozen=True, slots=True)
class Header:
    """The design's name and the part it targets."""

    name: str
    part: str


@dataclass(frozen=True, slots=True)
class Instance:
    """A site in use. ``lines`` name its features without the site's prefix.

    ``line``, here and below, is the place in the file. Equality ignores it.
    """

    name: str
    site_type: str
    site: str
    lines: tuple[FasmLine, ...]
    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Pin:
    """A pin of an instance."""

    instance: str
    name: str
    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Pip(PipName):
    """A PIP of a net."""

    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Net:
    """A routed net, driven by one pin or by the tie-offs of a constant."""

    name: str
    source: Pin | Constant
    sinks: tuple[Pin, ...]
    pips: tuple[Pip, ...]
    line: int | None = field(default=None, compare=False)


@dataclass(frozen=True, slots=True)
class Design:
    """A FASM++ file. A plain FASM file has no header and holds only lines."""

    header: Header | None
    items: tuple[FasmLine | Instance | Net, ...]

    def to_string(self) -> str:
        """Return FASM++ text that parses to an equal design."""
        return _native.design_to_str(self)


def parse_design(text: str) -> Design:
    """Parse FASM++ text. Raises FasmSyntaxError or FasmValidationError.

    Every FASM file is also a FASM++ file.
    """
    design = _native.parse_design(text)
    logger.debug("Parsed {} FASM++ item(s)", len(design.items))
    return design


def parse_design_file(path: Path) -> Design:
    """Parse a UTF-8 FASM++ file. Raises as :func:`parse_design` does."""
    return parse_design(path.read_text(encoding="utf-8"))
