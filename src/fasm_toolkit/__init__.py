"""fasm-toolkit: parse, edit and write FPGA Assembly (FASM).

    >>> from fasm_toolkit import parse_string
    >>> file = parse_string("CLB.A[3:0] = 4'b1010")
    >>> file.to_string(canonical=True).split()
    ['CLB.A[1]', 'CLB.A[3]']

The names of openXC7's ``fasm`` package are available here too, so its users
can write ``import fasm_toolkit as fasm``.
"""

from loguru import logger

from fasm_toolkit import output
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
    "Editor",
    "FasmBuildError",
    "FasmBuilder",
    "FasmError",
    "FasmFile",
    "FasmLine",
    "FasmMergeError",
    "FasmSyntaxError",
    "FasmValidationError",
    "Selection",
    "SetFasmFeature",
    "ValueFormat",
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

# Follow loguru's guidance for libraries: stay silent unless the consuming
# application explicitly opts in with ``logger.enable("fasm_toolkit")``. The CLI
# enables it (see fasm_toolkit.cli).
logger.disable("fasm_toolkit")

try:
    from importlib.metadata import PackageNotFoundError
    from importlib.metadata import version as _version

    __version__ = _version("fasm-toolkit")
except PackageNotFoundError:  # pragma: no cover
    __version__ = "0.0.0"
