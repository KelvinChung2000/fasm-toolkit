"""fasm-toolkit: parse, edit and write FPGA Assembly (FASM).

Start with :func:`parse_string` or :class:`FasmBuilder`. The names of openXC7's
``fasm`` package work here too, after ``import fasm_toolkit as fasm``.
"""

from loguru import logger

from fasm_toolkit import output
from fasm_toolkit.assemble import AssembledBits, FeatureBits, Resolver, assemble
from fasm_toolkit.dsl import (
    Editor,
    FasmBuilder,
    Selection,
    bits,
    edit,
)
from fasm_toolkit.emit import (
    canonical_features,
    fasm_line_to_string,
    fasm_tuple_to_string,
    fasm_value_to_str,
    set_feature_to_str,
    set_feature_width,
)
from fasm_toolkit.errors import (
    FasmAssemblyError,
    FasmBuildError,
    FasmError,
    FasmMergeError,
    FasmSyntaxError,
    FasmValidationError,
    UnknownFeatureError,
)
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import (
    Address,
    Annotation,
    FasmLine,
    SetFasmFeature,
    ValueFormat,
)
from fasm_toolkit.parser import (
    parse_fasm_filename,
    parse_fasm_string,
    parse_file,
    parse_string,
)

__all__ = [
    "Address",
    "Annotation",
    "AssembledBits",
    "Editor",
    "FasmAssemblyError",
    "FasmBuildError",
    "FasmBuilder",
    "FasmError",
    "FasmFile",
    "FasmLine",
    "FasmMergeError",
    "FasmSyntaxError",
    "FasmValidationError",
    "FeatureBits",
    "Resolver",
    "Selection",
    "SetFasmFeature",
    "UnknownFeatureError",
    "ValueFormat",
    "assemble",
    "bits",
    "canonical_features",
    "edit",
    "fasm_line_to_string",
    "fasm_tuple_to_string",
    "fasm_value_to_str",
    "output",
    "parse_fasm_filename",
    "parse_fasm_string",
    "parse_file",
    "parse_string",
    "set_feature_to_str",
    "set_feature_width",
]

logger.disable("fasm_toolkit")

try:
    from importlib.metadata import PackageNotFoundError
    from importlib.metadata import version as _version

    __version__ = _version("fasm-toolkit")
except PackageNotFoundError:  # pragma: no cover
    __version__ = "0.1.0"
