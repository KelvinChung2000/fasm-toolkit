"""Named tuples for the reference FASM interface."""

from enum import Enum
from typing import NamedTuple

from fasm_toolkit import ir
from fasm_toolkit.emit import escape_annotation_value

__all__ = ["Annotation", "FasmLine", "SetFasmFeature", "ValueFormat"]


class ValueFormat(Enum):
    """Number formats with the reference package's integer codes."""

    PLAIN = 0
    VERILOG_DECIMAL = 1
    VERILOG_HEX = 2
    VERILOG_BINARY = 3
    VERILOG_OCTAL = 4


_NATIVE_FORMAT = {fmt: ir.ValueFormat[fmt.name] for fmt in ValueFormat}
_REFERENCE_FORMAT = {native: fmt for fmt, native in _NATIVE_FORMAT.items()}


class SetFasmFeature(NamedTuple):
    """A feature assignment. ``value_format`` is None for an implicit one."""

    feature: str
    start: int | None
    end: int | None
    value: int
    value_format: ValueFormat | None


class Annotation(NamedTuple):
    """A ``name = "value"`` annotation, with escapes in ``value`` kept as written."""

    name: str
    value: str


class FasmLine(NamedTuple):
    """One FASM line. Absent parts are None."""

    set_feature: SetFasmFeature | None
    annotations: tuple[Annotation, ...] | None
    comment: str | None


def _to_set_feature(feature: ir.SetFeature) -> SetFasmFeature:
    address = feature.address
    value = feature.value
    return SetFasmFeature(
        feature=feature.name,
        start=None if address is None else address.low,
        end=None if address is None else address.high,
        value=1 if value is None else value.value,
        value_format=None if value is None else _REFERENCE_FORMAT[value.format],
    )


def _to_line(line: str | ir.FasmLine) -> FasmLine:
    if isinstance(line, str):
        return FasmLine(SetFasmFeature(line, None, None, 1, None), None, None)
    annotations = None
    if line.annotations:
        annotations = tuple(
            Annotation(name=a.name, value=escape_annotation_value(a.value))
            for a in line.annotations
        )
    return FasmLine(
        set_feature=None if line.feature is None else _to_set_feature(line.feature),
        annotations=annotations,
        comment=line.comment,
    )
