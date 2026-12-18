"""Group, merge and sort FASM lines."""

from collections.abc import Callable, Iterable, Iterator
from enum import Enum, auto
from typing import Any, Generic, Protocol, TypeAlias, TypeVar

from fasm_toolkit.errors import FasmMergeError
from fasm_toolkit.model import Annotation, FasmFeature, ValueFormat

FeatureFields: TypeAlias = tuple[str, int | None, int | None, int, ValueFormat | None]
LineFields: TypeAlias = tuple[
    FeatureFields | None, tuple[Annotation, ...] | None, str | None
]
Line = TypeVar("Line", bound=LineFields)


class SupportsLessThan(Protocol):
    """A value that ``sorted`` can order."""

    def __lt__(self, other: Any, /) -> bool: ...  # noqa: ANN401


def is_only_comment(line: LineFields) -> bool:
    """Whether the line has a non-empty comment and nothing else."""
    feature, annotations, comment = line
    return not feature and not annotations and bool(comment)


def is_only_annotation(line: LineFields) -> bool:
    """Whether the line has annotations and nothing else."""
    feature, annotations, comment = line
    return not feature and bool(annotations) and not comment


def is_blank_line(line: LineFields) -> bool:
    """Whether the line has no content. An empty comment counts as blank."""
    feature, annotations, comment = line
    return not (feature or annotations or comment)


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


def _group_feature(group: list[Line]) -> FeatureFields | None:
    for feature, _, _ in group:
        if feature:
            return feature
    return None


def _group_name(group: list[Line]) -> str:
    feature = _group_feature(group)
    assert feature is not None
    return feature[0]


class LineMerger(Generic[Line]):
    """Collect lines into groups, then merge and sort them.

    Lines are read by position and pass through unchanged. ``feature_line``
    builds the line for a merged feature. A comment group attaches to the line
    after it, and ``repeat_comment_groups`` writes it again when another follows.
    """

    def __init__(
        self,
        *,
        repeat_comment_groups: bool,
        feature_line: Callable[[FasmFeature], Line],
        blank_line: Line,
    ) -> None:
        self._repeat_comment_groups = repeat_comment_groups
        self._feature_line = feature_line
        self._blank_line = blank_line
        self._state = _GroupState.NO_GROUP
        self._groups: list[list[Line]] = []
        self._current_group: list[Line] | None = None

    def _close_group(self) -> None:
        if self._current_group is not None:
            self._groups.append(self._current_group)
        self._current_group = None
        self._state = _GroupState.NO_GROUP

    def _open_group(self, line: Line, state: _GroupState) -> None:
        self._close_group()
        self._current_group = [line]
        self._state = state

    def add(self, line: Line) -> None:
        """Add one line, in input order."""
        if self._state is _GroupState.IN_COMMENT_GROUP:
            self._add_to_comment_group(line)
        elif line[0]:
            if self._state is _GroupState.IN_ANNOTATION_GROUP:
                self._close_group()
            self._groups.append([line])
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

    def _add_to_comment_group(self, line: Line) -> None:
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
        kept: list[list[Line]] = []
        kept_names: set[str] = set()
        mergeable: dict[str, list[Line]] = {}
        for group in self._groups:
            feature, annotations, comment = group[0]
            if len(group) == 1 and feature and not annotations and not comment:
                mergeable.setdefault(feature[0], []).append(group[0])
            else:
                kept.append(group)
                kept_names.update(line[0][0] for line in group if line[0])
        for name, lines in mergeable.items():
            if len(lines) > 1 and name not in kept_names:
                merged = merge_features(_as_feature(line) for line in lines)
                kept.append([self._feature_line(merged)])
            else:
                kept.extend([self._bare_line(line)] for line in lines)
        self._groups = kept

    def _bare_line(self, line: Line) -> Line:
        if line[1] is None and line[2] is None:
            return line
        return self._feature_line(_as_feature(line))

    def sorted_lines(
        self,
        *,
        is_zero_feature: Callable[[str], bool] | None = None,
        sort_key: Callable[[str], SupportsLessThan] | None = None,
    ) -> Iterator[Line]:
        """Yield the groups in tile order, with a blank line between tiles.

        The tile is the first dotted part of a feature name. ``sort_key`` orders
        tiles. A tile is left out if ``is_zero_feature`` holds for all its features.
        """
        tiles: dict[str, list[list[Line]]] = {}
        output: list[list[Line]] = []
        featureless: list[list[Line]] = []
        for group in self._groups:
            feature = _group_feature(group)
            if feature is None:
                featureless.append(group)
            else:
                tiles.setdefault(feature[0].split(".")[0], []).append(group)
        for tile in sorted(tiles, key=sort_key):
            lines = [
                line for group in sorted(tiles[tile], key=_group_name) for line in group
            ]
            if is_zero_feature is None or not all(
                is_zero_feature(line[0][0]) for line in lines if line[0]
            ):
                output.append(lines)
        for index, group in enumerate(output + featureless):
            if index:
                yield self._blank_line
            yield from group


def _as_feature(line: LineFields) -> FasmFeature:
    feature = line[0]
    assert feature is not None
    return feature if type(feature) is FasmFeature else FasmFeature(*feature)
