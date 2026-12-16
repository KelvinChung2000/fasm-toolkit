"""Build new FASM with :class:`FasmBuilder`, or change a file with :func:`edit`."""

from fasm_toolkit.dsl.builder import FasmBuilder, bits
from fasm_toolkit.dsl.query import Editor, Selection, edit

__all__ = [
    "FasmBuilder",
    "bits",
    "edit",
    "Editor",
    "Selection",
]
