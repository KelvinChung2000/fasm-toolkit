"""Parse FASM text with the native parser."""

from pathlib import Path

from loguru import logger

from fasm_toolkit import _native
from fasm_toolkit._collector import paused_collector
from fasm_toolkit.errors import FasmError
from fasm_toolkit.file import FasmFile


def parse_string(text: str) -> FasmFile:
    """Parse FASM text. Raises FasmSyntaxError or FasmValidationError.

    Garbage collection is paused for the whole process while it parses.

    >>> parse_string("a.b.c = 1")[0].feature.name
    'a.b.c'
    """
    try:
        with paused_collector():
            lines = _native.parse(text)
    except FasmError as exc:
        logger.debug("FASM error: {}", exc)
        raise
    logger.debug("Parsed {} FASM line(s) from {} characters", len(lines), len(text))
    return FasmFile(lines)


def parse_file(path: str | Path) -> FasmFile:
    """Parse a UTF-8 FASM file. Raises as :func:`parse_string` does."""
    logger.debug("Reading FASM file: {}", path)
    return parse_string(Path(path).read_text(encoding="utf-8"))
