"""Parsing under the function names of the ``fasm`` package."""

from pathlib import Path

from fasm_toolkit._collector import paused_collector
from fasm_toolkit.file import FasmFile
from fasm_toolkit.old_fasm.model import FasmLine, to_old_line
from fasm_toolkit.parser import parse_file, parse_string


def _to_old_lines(file: FasmFile) -> list[FasmLine]:
    with paused_collector():
        return list(map(to_old_line, file))


def parse_fasm_string(s: str) -> list[FasmLine]:
    """Parse FASM text. Raises as :func:`fasm_toolkit.parse_string` does."""
    return _to_old_lines(parse_string(s))


def parse_fasm_filename(filename: str | Path) -> list[FasmLine]:
    """Parse a UTF-8 FASM file. Raises as :func:`fasm_toolkit.parse_string` does."""
    return _to_old_lines(parse_file(filename))
