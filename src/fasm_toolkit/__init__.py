"""fasm-toolkit: parse, edit and write FPGA Assembly (FASM).

Start with :func:`parse_string` or :class:`FasmBuilder`. Code written for the
``fasm`` package can import :mod:`fasm_toolkit.old_fasm` instead.
"""

from importlib.metadata import version

from loguru import logger

from fasm_toolkit._merge import merge_features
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
    FasmFeature,
    FasmLine,
    ValueFormat,
)
from fasm_toolkit.parser import parse_file, parse_string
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
    "FasmFeature",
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
    "compile_design",
    "edit",
    "find_routes",
    "lift_design",
    "merge_features",
    "occupy",
    "parse_design",
    "parse_design_file",
    "parse_file",
    "parse_string",
]

logger.disable("fasm_toolkit")

__version__ = version("fasm-toolkit")
