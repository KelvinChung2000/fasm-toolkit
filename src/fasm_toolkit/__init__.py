"""fasm-toolkit: parse, edit and write FPGA Assembly (FASM).

Start with :func:`parse_string` or :class:`FasmBuilder`. The names of openXC7's
``fasm`` package work here too, after ``import fasm_toolkit as fasm``.
"""

from loguru import logger

from fasm_toolkit import output
from fasm_toolkit.compiler import (
    DesignError,
    Diagnostic,
    Occupancy,
    compile_design,
    occupy,
)
from fasm_toolkit.design import (
    Design,
    Header,
    Instance,
    Net,
    Pin,
    Pip,
    parse_design,
    parse_design_file,
)
from fasm_toolkit.device import (
    Constant,
    Device,
    NodeId,
    PinDirection,
    PipId,
    PipKind,
    PipName,
    SiteFeature,
    SiteId,
    SitePin,
    TileFeature,
    TileId,
    WireId,
)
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
    DeviceDatabaseError,
    FasmBuildError,
    FasmError,
    FasmMergeError,
    FasmSyntaxError,
    FasmValidationError,
    UndocumentedPipError,
    UnknownNameError,
    UnroutableError,
    UnsupportedSiteError,
)
from fasm_toolkit.file import FasmFile
from fasm_toolkit.lift import lift_design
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
from fasm_toolkit.prjxray import PrjxrayDevice
from fasm_toolkit.router import Route, find_routes

__all__ = [
    "Address",
    "Annotation",
    "Constant",
    "Design",
    "DesignError",
    "Device",
    "DeviceDatabaseError",
    "Diagnostic",
    "Editor",
    "FasmBuildError",
    "FasmBuilder",
    "FasmError",
    "FasmFile",
    "FasmLine",
    "FasmMergeError",
    "FasmSyntaxError",
    "FasmValidationError",
    "Header",
    "Instance",
    "Net",
    "NodeId",
    "Occupancy",
    "Pin",
    "PinDirection",
    "Pip",
    "PipId",
    "PipKind",
    "PipName",
    "PrjxrayDevice",
    "Route",
    "Selection",
    "SetFasmFeature",
    "SiteFeature",
    "SiteId",
    "SitePin",
    "TileFeature",
    "TileId",
    "UndocumentedPipError",
    "UnknownNameError",
    "UnroutableError",
    "UnsupportedSiteError",
    "ValueFormat",
    "WireId",
    "bits",
    "canonical_features",
    "compile_design",
    "edit",
    "fasm_line_to_string",
    "fasm_tuple_to_string",
    "fasm_value_to_str",
    "find_routes",
    "lift_design",
    "occupy",
    "output",
    "parse_design",
    "parse_design_file",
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
