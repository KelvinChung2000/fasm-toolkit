"""Line types with the field names of the ``fasm`` package.

The fields are in the same order as in :mod:`fasm_toolkit.model`, so conversion
copies them by position.
"""

from typing import NamedTuple

from fasm_toolkit import model
from fasm_toolkit.model import Annotation, ValueFormat

__all__ = ["Annotation", "FasmLine", "SetFasmFeature", "ValueFormat"]


class SetFasmFeature(NamedTuple):
    """A feature assignment such as ``feature[end:start] = value``."""

    feature: str
    start: int | None = None
    end: int | None = None
    value: int = 1
    value_format: ValueFormat | None = None


class FasmLine(NamedTuple):
    """One FASM line. Absent parts are None."""

    set_feature: SetFasmFeature | None = None
    annotations: tuple[Annotation, ...] | None = None
    comment: str | None = None


def to_old_feature(feature: model.FasmFeature) -> SetFasmFeature:
    """Return the feature with the old field names."""
    return SetFasmFeature(*feature)


def from_old_feature(feature: SetFasmFeature) -> model.FasmFeature:
    """Return the feature with the field names of :mod:`fasm_toolkit`."""
    return model.FasmFeature(*feature)


def to_old_line(line: model.FasmLine) -> FasmLine:
    """Return the line with the old field names."""
    feature, annotations, comment = line
    return FasmLine(feature and SetFasmFeature(*feature), annotations, comment)


def from_old_line(line: FasmLine) -> model.FasmLine:
    """Return the line with the field names of :mod:`fasm_toolkit`."""
    feature, annotations, comment = line
    return model.FasmLine(
        feature and model.FasmFeature(*feature),
        annotations and tuple(Annotation(*annotation) for annotation in annotations),
        comment,
    )
