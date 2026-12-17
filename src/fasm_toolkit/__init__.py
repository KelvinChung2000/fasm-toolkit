"""fasm-toolkit: parse, edit and write FPGA Assembly (FASM).

Start with :func:`parse_string` or :class:`FasmBuilder`. Code written for the
``fasm`` package can import :mod:`fasm_toolkit.old_fasm` instead.
"""

from loguru import logger

from fasm_toolkit._merge import merge_features
from fasm_toolkit.dsl import (
    Editor,
    FasmBuilder,
    Selection,
    bits,
    edit,
)
from fasm_toolkit.errors import (
    FasmBuildError,
    FasmError,
    FasmMergeError,
    FasmSyntaxError,
    FasmValidationError,
)
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import (
    Address,
    Annotation,
    FasmFeature,
    FasmLine,
    ValueFormat,
)
from fasm_toolkit.parser import parse_file, parse_string

__all__ = [
    "Address",
    "Annotation",
    "Editor",
    "FasmBuildError",
    "FasmBuilder",
    "FasmError",
    "FasmFeature",
    "FasmFile",
    "FasmLine",
    "FasmMergeError",
    "FasmSyntaxError",
    "FasmValidationError",
    "Selection",
    "ValueFormat",
    "bits",
    "edit",
    "merge_features",
    "parse_file",
    "parse_string",
]

logger.disable("fasm_toolkit")

try:
    from importlib.metadata import PackageNotFoundError
    from importlib.metadata import version as _version

    __version__ = _version("fasm-toolkit")
except PackageNotFoundError:  # pragma: no cover
    __version__ = "0.1.0"
