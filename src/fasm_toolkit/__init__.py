"""fasm-toolkit: parse, edit and write FPGA Assembly (FASM).

Start with :func:`parse_string` or :class:`FasmBuilder`. Code written for the
``fasm`` package can import :mod:`fasm_toolkit.old_fasm` instead.
"""

from importlib.metadata import version

from loguru import logger

from fasm_toolkit._merge import merge_features
from fasm_toolkit._native import Device
from fasm_toolkit.compiler import (
    DesignError,
    Diagnostic,
    Occupancy,
    Via,
    compile_design,
    occupy,
    route_design,
    upgrade_design,
)
from fasm_toolkit.design import (
    Design,
    Header,
    Instance,
    Net,
    Pin,
    Version,
    WrittenDesign,
    load_design,
    parse_design,
    parse_design_file,
    write_design,
)
from fasm_toolkit.device import (
    Constant,
    Footprint,
    NodeId,
    PinDirection,
    PipId,
    PipKind,
    PipName,
    PortWire,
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
    FasmLoadError,
    FasmMergeError,
    FasmSyntaxError,
    FasmValidationError,
    LanguageServerError,
    UndocumentedPipError,
    UnknownNameError,
    UnroutableError,
    UnsupportedSiteError,
)
from fasm_toolkit.file import FasmFile
from fasm_toolkit.lift import lift_design
from fasm_toolkit.macros import Hdl, anchors, footprint, stub
from fasm_toolkit.model import (
    Address,
    Annotation,
    FasmFeature,
    FasmLine,
    ValueFormat,
)
from fasm_toolkit.parser import parse_file, parse_string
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
    "FasmLoadError",
    "FasmMergeError",
    "FasmSyntaxError",
    "FasmValidationError",
    "Footprint",
    "Hdl",
    "Header",
    "Instance",
    "LanguageServerError",
    "Net",
    "NodeId",
    "Occupancy",
    "Pin",
    "PinDirection",
    "PipId",
    "PipKind",
    "PipName",
    "PortWire",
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
    "Version",
    "Via",
    "WireId",
    "WrittenDesign",
    "anchors",
    "bits",
    "compile_design",
    "edit",
    "find_routes",
    "footprint",
    "lift_design",
    "load_design",
    "merge_features",
    "occupy",
    "parse_design",
    "parse_design_file",
    "parse_file",
    "parse_string",
    "route_design",
    "stub",
    "upgrade_design",
    "write_design",
]

logger.disable("fasm_toolkit")

__version__ = version("fasm-toolkit")
