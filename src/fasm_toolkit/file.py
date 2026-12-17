"""An immutable FASM file and the operations on it."""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Self, overload

from loguru import logger

from fasm_toolkit._merge import LineMerger
from fasm_toolkit.model import FasmFeature, FasmLine

if TYPE_CHECKING:
    from _typeshed import SupportsRichComparison


@dataclass(frozen=True, slots=True)
class FasmFile(Sequence[FasmLine]):
    """An immutable sequence of FASM lines. Every operation returns a new file."""

    lines: tuple[FasmLine, ...] = ()

    def __iter__(self) -> Iterator[FasmLine]:
        """Iterate over the lines."""
        return iter(self.lines)

    def __len__(self) -> int:
        """Return the number of lines."""
        return len(self.lines)

    @overload
    def __getitem__(self, index: int) -> FasmLine: ...
    @overload
    def __getitem__(self, index: slice) -> Self: ...
    def __getitem__(self, index: int | slice) -> FasmLine | Self:
        """Return one line, or a new file for a slice."""
        if isinstance(index, slice):
            return type(self)(self.lines[index])
        return self.lines[index]

    def features(self) -> Iterator[FasmFeature]:
        """Yield every feature in order."""
        return (line.feature for line in self.lines if line.feature is not None)

    def feature_lines(self) -> Iterator[FasmLine]:
        """Yield only lines that assign a feature."""
        return (line for line in self.lines if line.feature is not None)

    def filter(self, predicate: Callable[[FasmLine], bool]) -> Self:
        """Keep only lines for which ``predicate`` holds."""
        return type(self)(tuple(filter(predicate, self.lines)))

    def with_feature_prefix(self, prefix: str) -> Self:
        """Keep only feature lines whose feature name starts with ``prefix``."""
        return type(self)(
            tuple(
                line
                for line in self.lines
                if line.feature is not None and line.feature.name.startswith(prefix)
            )
        )

    def without_comments(self) -> Self:
        """Drop comments, then drop lines left blank by that removal."""
        stripped = (line._replace(comment=None) for line in self.lines)
        return type(self)(tuple(line for line in stripped if not line.is_blank))

    def without_annotations(self) -> Self:
        """Drop annotations, then drop lines left blank by that removal."""
        stripped = (line._replace(annotations=None) for line in self.lines)
        return type(self)(tuple(line for line in stripped if not line.is_blank))

    def append(self, line: FasmLine) -> Self:
        """Return a new file with ``line`` appended."""
        return type(self)((*self.lines, line))

    def extend(self, lines: Iterable[FasmLine]) -> Self:
        """Return a new file with ``lines`` appended."""
        return type(self)((*self.lines, *lines))

    def to_string(self, *, canonical: bool = False) -> str:
        """Return FASM text, with one sorted line per set bit when ``canonical``."""
        if canonical:
            texts = (
                bit.to_string()
                for feature in self.features()
                for bit in feature.canonical_bits()
            )
            return "\n".join(sorted(set(texts))) + "\n"
        return "\n".join(line.to_string() for line in self.lines) + "\n"

    def canonical(self) -> Self:
        """Return one line per set bit, sorted and without duplicates."""
        bits = {
            bit.to_string(): bit
            for feature in self.features()
            for bit in feature.canonical_bits()
        }
        result = type(self)(tuple(FasmLine(bits[text]) for text in sorted(bits)))
        logger.debug("canonical: {} line(s) -> {} line(s)", len(self), len(result))
        return result

    def merged(
        self,
        *,
        is_zero_feature: Callable[[str], bool] | None = None,
        sort_key: Callable[[str], SupportsRichComparison] | None = None,
    ) -> Self:
        """Merge bit ranges and sort by tile, with a blank line between tiles.

        The tile is the first dotted part of a feature name. ``sort_key`` orders
        tiles. A tile is left out if ``is_zero_feature`` holds for all its features.
        """
        merger = LineMerger(repeat_comment_groups=False)
        for line in self.lines:
            merger.add(line)
        merger.merge_addresses()
        merged = merger.sorted_lines(is_zero_feature=is_zero_feature, sort_key=sort_key)
        result = type(self)(tuple(merged))
        logger.debug("merged: {} line(s) -> {} line(s)", len(self), len(result))
        return result
