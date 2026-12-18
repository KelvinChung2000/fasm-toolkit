"""Grouping, merging and sorting under the names of the ``fasm`` package."""

from collections.abc import Callable, Iterable, Iterator

from fasm_toolkit import _merge
from fasm_toolkit._merge import SupportsLessThan
from fasm_toolkit.model import FasmFeature
from fasm_toolkit.old_fasm.model import (
    FasmLine,
    SetFasmFeature,
    from_old_feature,
    to_old_feature,
)


def is_only_comment(line: FasmLine) -> bool:
    """Whether the line has a non-empty comment and nothing else."""
    return _merge.is_only_comment(line)


def is_only_annotation(line: FasmLine) -> bool:
    """Whether the line has annotations and nothing else."""
    return _merge.is_only_annotation(line)


def is_blank_line(line: FasmLine) -> bool:
    """Whether the line has no content. An empty comment counts as blank."""
    return _merge.is_blank_line(line)


def merge_features(features: Iterable[SetFasmFeature]) -> SetFasmFeature:
    """Combine writes to one feature into a single binary value from bit 0.

    Raises as :func:`fasm_toolkit.merge_features` does.
    """
    return to_old_feature(_merge.merge_features(map(from_old_feature, features)))


class MergeModel:
    """Collect lines into groups, then merge and sort them.

    A comment group attaches to the line after it. As in ``fasm``, the group is
    written again when another group follows it.
    """

    def __init__(self) -> None:
        self._merger = _merge.LineMerger(
            repeat_comment_groups=True,
            feature_line=_feature_line,
            blank_line=FasmLine(),
        )

    def add_to_model(self, line: FasmLine) -> None:
        """Add one line, in input order."""
        self._merger.add(line)

    def merge_addresses(self) -> None:
        """Merge writes to the same feature. Call after the last line."""
        self._merger.merge_addresses()

    def output_sorted_lines(
        self,
        zero_function: Callable[[str], bool] | None = None,
        sort_key: Callable[[str], SupportsLessThan] | None = None,
    ) -> Iterator[FasmLine]:
        """Yield the groups in tile order, with a blank line between tiles.

        ``sort_key`` orders tiles. A tile is left out if ``zero_function`` holds
        for all its features.
        """
        return self._merger.sorted_lines(
            is_zero_feature=zero_function, sort_key=sort_key
        )


def _feature_line(feature: FasmFeature) -> FasmLine:
    return FasmLine(to_old_feature(feature))


def merge_and_sort(
    model: Iterable[FasmLine],
    zero_function: Callable[[str], bool] | None = None,
    sort_key: Callable[[str], SupportsLessThan] | None = None,
) -> Iterator[FasmLine]:
    """Merge bit ranges and sort by tile. See :class:`MergeModel`."""
    groups = MergeModel()
    for line in model:
        groups.add_to_model(line)
    groups.merge_addresses()
    return groups.output_sorted_lines(zero_function, sort_key)
