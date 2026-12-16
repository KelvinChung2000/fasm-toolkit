"""An immutable FASM file and the operations on it."""

from __future__ import annotations

from collections.abc import Callable, Iterable, Iterator, Sequence
from dataclasses import dataclass
from typing import TYPE_CHECKING, Self, overload

from loguru import logger

from fasm_toolkit.emit import (
    canonical_features,
    fasm_tuple_to_string,
    set_feature_to_str,
)
from fasm_toolkit.model import FasmLine, SetFasmFeature
from fasm_toolkit.output import merge_and_sort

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

    def features(self) -> Iterator[SetFasmFeature]:
        """Yield every feature in order."""
        return (line.set_feature for line in self.lines if line.set_feature is not None)

    def feature_lines(self) -> Iterator[FasmLine]:
        """Yield only lines that assign a feature."""
        return (line for line in self.lines if line.set_feature is not None)

    def filter(self, predicate: Callable[[FasmLine], bool]) -> Self:
        """Keep only lines for which ``predicate`` holds."""
        return type(self)(tuple(filter(predicate, self.lines)))

    def with_feature_prefix(self, prefix: str) -> Self:
        """Keep only feature lines whose feature name starts with ``prefix``."""
        return type(self)(
            tuple(
                line
                for line in self.lines
                if line.set_feature is not None
                and line.set_feature.feature.startswith(prefix)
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
        """Return FASM text. See :func:`~fasm_toolkit.emit.fasm_tuple_to_string`."""
        return fasm_tuple_to_string(self.lines, canonical=canonical)

    def canonical(self) -> Self:
        """Return one line per set bit, sorted and without duplicates."""
        unique = {
            set_feature_to_str(bit): bit
            for feature in self.features()
            for bit in canonical_features(feature)
        }
        result = type(self)(tuple(FasmLine(unique[text]) for text in sorted(unique)))
        logger.debug("canonical: {} line(s) -> {} line(s)", len(self), len(result))
        return result

    def merged(
        self,
        *,
        zero_function: Callable[[str], bool] | None = None,
        sort_key: Callable[[str], SupportsRichComparison] | None = None,
    ) -> Self:
        """Merge bit ranges and sort by tile, writing each comment group once.

        See :class:`~fasm_toolkit.output.MergeModel` for the arguments.
        """
        result = type(self)(
            tuple(
                merge_and_sort(
                    self.lines,
                    zero_function=zero_function,
                    sort_key=sort_key,
                    repeat_comment_groups=False,
                )
            )
        )
        logger.debug("merged: {} line(s) -> {} line(s)", len(self), len(result))
        return result
