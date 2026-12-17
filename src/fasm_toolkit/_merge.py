"""Group, merge and sort FASM lines."""

from collections.abc import Callable, Iterable, Iterator
from enum import Enum, auto
from typing import Any, Protocol

from fasm_toolkit.errors import FasmMergeError
from fasm_toolkit.model import FasmFeature, FasmLine, ValueFormat


class SupportsLessThan(Protocol):
    """A value that ``sorted`` can order."""

    def __lt__(self, other: Any, /) -> bool: ...  # noqa: ANN401


def is_only_comment(line: FasmLine) -> bool:
    """Whether the line has a non-empty comment and nothing else."""
    return not line.feature and not line.annotations and bool(line.comment)


def is_only_annotation(line: FasmLine) -> bool:
    """Whether the line has annotations and nothing else."""
    return not line.feature and bool(line.annotations) and not line.comment


def is_blank_line(line: FasmLine) -> bool:
    """Whether the line has no content. An empty comment counts as blank."""
    return not (line.feature or line.annotations or line.comment)


def merge_features(features: Iterable[FasmFeature]) -> FasmFeature:
    """Combine writes to one feature into a single binary value from bit 0.

    Raises FasmMergeError for different features, or for a bit that is both set
    and cleared.
    """
    features = list(features)
    names = {feature.name for feature in features}
    if len(names) != 1:
        raise FasmMergeError(f"merge_features requires one feature name, got {names}")
    (name,) = names
    set_bits = written_bits = 0
    for feature in features:
        start = feature.low or 0
        written = (1 << feature.checked_width()) - 1 << start
        value = feature.value << start
        conflict = (set_bits ^ value) & written_bits & written
        if conflict:
            raise FasmMergeError(
                f"bit {conflict.bit_length() - 1} of {name} is both set and cleared"
            )
        set_bits |= value
        written_bits |= written
    return FasmFeature(
        name=name,
        low=0,
        high=written_bits.bit_length() - 1,
        value=set_bits,
        value_format=ValueFormat.VERILOG_BINARY,
    )


class _GroupState(Enum):
    NO_GROUP = auto()
    IN_COMMENT_GROUP = auto()
    IN_ANNOTATION_GROUP = auto()


def _group_feature(group: list[FasmLine]) -> FasmFeature | None:
    return next((line.feature for line in group if line.feature), None)


class LineMerger:
    """Collect lines into groups, then merge and sort them.

    A comment group attaches to the line after it. ``repeat_comment_groups``
    writes such a group again when another group follows it.
    """

    def __init__(self, *, repeat_comment_groups: bool) -> None:
        self._repeat_comment_groups = repeat_comment_groups
        self._state = _GroupState.NO_GROUP
        self._groups: list[list[FasmLine]] = []
        self._current_group: list[FasmLine] | None = None

    def _close_group(self) -> None:
        if self._current_group is not None:
            self._groups.append(self._current_group)
        self._current_group = None
        self._state = _GroupState.NO_GROUP

    def _open_group(self, line: FasmLine, state: _GroupState) -> None:
        self._close_group()
        self._current_group = [line]
        self._state = state

    def add(self, line: FasmLine) -> None:
        """Add one line, in input order."""
        if self._state is _GroupState.IN_COMMENT_GROUP:
            self._add_to_comment_group(line)
        elif self._state is _GroupState.IN_ANNOTATION_GROUP and is_only_annotation(
            line
        ):
            assert self._current_group is not None
            self._current_group.append(line)
        elif is_only_comment(line):
            self._open_group(line, _GroupState.IN_COMMENT_GROUP)
        elif is_only_annotation(line):
            self._open_group(line, _GroupState.IN_ANNOTATION_GROUP)
        else:
            if self._state is _GroupState.IN_ANNOTATION_GROUP:
                self._close_group()
            if not is_blank_line(line):
                self._groups.append([line])

    def _add_to_comment_group(self, line: FasmLine) -> None:
        group = self._current_group
        assert group is not None
        if not is_blank_line(line):
            group.append(line)
        if is_only_comment(line):
            return
        if is_only_annotation(line):
            self._state = _GroupState.IN_ANNOTATION_GROUP
            return
        self._close_group()
        if self._repeat_comment_groups:
            self._current_group = group

    def merge_addresses(self) -> None:
        """Merge writes to the same feature. Call after the last line.

        Features with a comment or annotation keep their own line, and so do
        other writes to the same feature.
        """
        if self._state is not _GroupState.NO_GROUP:
            self._close_group()
        kept: list[list[FasmLine]] = []
        kept_names: set[str] = set()
        mergeable: dict[str, list[FasmFeature]] = {}
        for group in self._groups:
            feature, annotations, comment = group[0]
            if len(group) == 1 and feature and not annotations and not comment:
                mergeable.setdefault(feature.name, []).append(feature)
            else:
                kept.append(group)
                kept_names.update(line.feature.name for line in group if line.feature)
        for name, features in mergeable.items():
            if len(features) > 1 and name not in kept_names:
                features = [merge_features(features)]
            kept.extend([FasmLine(feature)] for feature in features)
        self._groups = kept

    def sorted_lines(
        self,
        *,
        is_zero_feature: Callable[[str], bool] | None = None,
        sort_key: Callable[[str], SupportsLessThan] | None = None,
    ) -> Iterator[FasmLine]:
        """Yield the groups in tile order, with a blank line between tiles.

        The tile is the first dotted part of a feature name. ``sort_key`` orders
        tiles. A tile is left out if ``is_zero_feature`` holds for all its features.
        """
        tiles: dict[str, list[tuple[str, list[FasmLine]]]] = {}
        output: list[list[FasmLine]] = []
        featureless: list[list[FasmLine]] = []
        for group in self._groups:
            feature = _group_feature(group)
            if feature is None:
                featureless.append(group)
            else:
                name = feature.name
                tiles.setdefault(name.split(".")[0], []).append((name, group))
        for tile in sorted(tiles, key=sort_key):
            lines = [
                line
                for _, group in sorted(tiles[tile], key=lambda named: named[0])
                for line in group
            ]
            if is_zero_feature is None or not all(
                is_zero_feature(line.feature.name) for line in lines if line.feature
            ):
                output.append(lines)
        for index, group in enumerate(output + featureless):
            if index:
                yield FasmLine()
            yield from group
