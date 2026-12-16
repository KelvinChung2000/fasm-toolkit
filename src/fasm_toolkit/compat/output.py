"""Group, merge and sort reference FASM tuples."""

from collections.abc import Callable, Iterable, Iterator
from dataclasses import dataclass
from typing import Any

from fasm_toolkit import ir, transform
from fasm_toolkit.compat.model import (
    _NATIVE_FORMAT,
    Annotation,
    FasmLine,
    SetFasmFeature,
    _to_line,
    _to_set_feature,
)
from fasm_toolkit.errors import FasmMergeError
from fasm_toolkit.parser import _unescape_annotation_value
from fasm_toolkit.transform import _GroupState, _MergeModel

__all__ = [
    "MergeModel",
    "is_blank_line",
    "is_only_annotation",
    "is_only_comment",
    "merge_and_sort",
    "merge_features",
]


def is_only_comment(line: FasmLine) -> str | bool | None:
    """Return the comment text for a comment-only line, otherwise a false value."""
    if line.set_feature or line.annotations:
        return False
    return line.comment


def is_only_annotation(line: FasmLine) -> bool | tuple[Annotation, ...] | None:
    """Test whether the line contains only annotations."""
    if line.set_feature:
        return False
    return line.annotations and not line.comment


def is_blank_line(line: FasmLine) -> bool:
    """Treat an empty comment as blank when grouping reference lines."""
    return not (line.set_feature or line.annotations or line.comment)


def _native_feature(feature: SetFasmFeature) -> ir.SetFeature:
    address = None
    if feature.start is not None:
        address = ir.Address(low=feature.start, high=feature.end)
    else:
        assert feature.end is None
    value = None
    if feature.value_format is not None:
        value = ir.FeatureValue(feature.value, _NATIVE_FORMAT[feature.value_format])
    return ir.SetFeature(name=feature.feature, address=address, value=value)


def merge_features(features: Iterable[SetFasmFeature]) -> SetFasmFeature:
    """Combine writes to a single feature into one binary vector."""
    try:
        merged = transform.merge_features([_native_feature(f) for f in features])
    except FasmMergeError as exc:
        raise AssertionError(str(exc)) from exc
    return _to_set_feature(merged)


@dataclass(frozen=True, slots=True, kw_only=True)
class _InputLine(ir.FasmLine):
    source: FasmLine


class MergeModel(_MergeModel):
    """Collect reference lines and merge their addressed features."""

    def add_to_model(self, line: FasmLine) -> None:
        """Group one line in input order."""
        feature = _native_feature(line.set_feature) if line.set_feature else None
        comments = (
            self.current_group if self.state is _GroupState.IN_COMMENT_GROUP else None
        )
        if line.annotations is None and line.comment is None:
            self.add(ir.FasmLine(feature))
        else:
            annotations = tuple(
                ir.Annotation(a.name, _unescape_annotation_value(a.value))
                for a in line.annotations or ()
            )
            self.add(
                _InputLine(
                    source=line,
                    feature=feature,
                    annotations=annotations,
                    comment=line.comment or None,
                )
            )
        if comments and self.state is _GroupState.NO_GROUP:
            self.current_group = comments

    def merge_addresses(self) -> None:
        """Merge eligible features after the last input line."""
        self.finish()
        try:
            super().merge_addresses()
        except FasmMergeError as exc:
            raise AssertionError(str(exc)) from exc

    def output_sorted_lines(
        self,
        zero_function: Callable[[str], bool] | None = None,
        sort_key: Callable[[str], Any] | None = None,
    ) -> Iterator[FasmLine]:
        """Yield groups in tile order with a blank line between groups."""
        for line in self.sorted_lines(zero_function, sort_key):
            yield line.source if isinstance(line, _InputLine) else _to_line(line)


def merge_and_sort(
    model: Iterable[FasmLine],
    zero_function: Callable[[str], bool] | None = None,
    sort_key: Callable[[str], Any] | None = None,
) -> Iterator[FasmLine]:
    """Merge addresses and sort tiles, omitting tiles with only zero features."""
    groups = MergeModel()
    for line in model:
        groups.add_to_model(line)
    groups.merge_addresses()
    return groups.output_sorted_lines(zero_function, sort_key)
