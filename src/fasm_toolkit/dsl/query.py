"""Select lines of an existing file and change only those lines."""

from __future__ import annotations

from typing import TYPE_CHECKING

from loguru import logger

from fasm_toolkit.dsl.builder import (
    check_feature,
    coerce_lines,
    default_value_format,
    validate_annotation_name,
    validate_feature_name,
)
from fasm_toolkit.emit import fasm_line_to_string
from fasm_toolkit.errors import FasmBuildError
from fasm_toolkit.file import FasmFile
from fasm_toolkit.model import (
    Address,
    Annotation,
    FasmLine,
    SetFasmFeature,
    ValueFormat,
)

if TYPE_CHECKING:
    from collections.abc import Callable, Iterable, Iterator


def edit(file: FasmFile) -> Editor:
    """Wrap an immutable :class:`FasmFile` in an :class:`Editor`."""
    return Editor(file)


def _matches(
    line: FasmLine,
    *,
    prefix: str | None,
    name: str | None,
    predicate: Callable[[FasmLine], bool] | None,
    has_annotation: str | None,
) -> bool:
    """Return whether ``line`` satisfies every supplied criterion (logical AND)."""
    if prefix is not None and (
        line.set_feature is None or not line.set_feature.feature.startswith(prefix)
    ):
        return False
    if name is not None and (
        line.set_feature is None or line.set_feature.feature != name
    ):
        return False
    if has_annotation is not None and not any(
        a.name == has_annotation for a in line.annotations or ()
    ):
        return False
    return predicate is None or predicate(line)


def _require_feature(line: FasmLine, op: str) -> SetFasmFeature:
    if line.set_feature is None:
        raise FasmBuildError(
            f"{op} requires a feature line, but selected line "
            f"{next(fasm_line_to_string(line))!r} has none; narrow the selection "
            f"(e.g. with prefix= or name=)"
        )
    return line.set_feature


class Editor:
    """Edit a :class:`FasmFile` without changing it.

    Every change returns a new ``Editor``. A selection belongs to the editor
    that made it, so select again after a change.
    """

    def __init__(self, file: FasmFile) -> None:
        self._file = file

    @property
    def file(self) -> FasmFile:
        """The current immutable file."""
        return self._file

    def select(
        self,
        *,
        prefix: str | None = None,
        name: str | None = None,
        predicate: Callable[[FasmLine], bool] | None = None,
        has_annotation: str | None = None,
    ) -> Selection:
        """Return the lines that match every given criterion.

        ``prefix`` and ``name`` compare the feature name. ``has_annotation`` is an
        annotation name. Without criteria, every line matches.
        """
        indices = tuple(
            i
            for i, line in enumerate(self._file.lines)
            if _matches(
                line,
                prefix=prefix,
                name=name,
                predicate=predicate,
                has_annotation=has_annotation,
            )
        )
        logger.debug("select: {} of {} line(s) matched", len(indices), len(self._file))
        return Selection(self, indices)

    def insert_before(
        self, selection: Selection, lines: FasmLine | Iterable[FasmLine]
    ) -> Editor:
        """Insert ``lines`` before the first line of ``selection``."""
        first = self._anchor_indices(selection, "insert_before")[0]
        return self._insert(lines, at=first)

    def insert_after(
        self, selection: Selection, lines: FasmLine | Iterable[FasmLine]
    ) -> Editor:
        """Insert ``lines`` after the last line of ``selection``."""
        last = self._anchor_indices(selection, "insert_after")[-1]
        return self._insert(lines, at=last + 1)

    def append(self, lines: FasmLine | Iterable[FasmLine]) -> Editor:
        """Append a single line or an iterable of lines to the end of the file."""
        return Editor(FasmFile(self._file.lines + coerce_lines(lines)))

    def _insert(self, lines: FasmLine | Iterable[FasmLine], *, at: int) -> Editor:
        old = self._file.lines
        return Editor(FasmFile(old[:at] + coerce_lines(lines) + old[at:]))

    def _anchor_indices(self, selection: Selection, op: str) -> tuple[int, ...]:
        """Return the selected indices if they are valid in this editor's file."""
        if selection.editor is not self:
            raise FasmBuildError(
                f"{op}: this selection was created from a different editor; "
                f"re-select on the editor you are inserting into (each transform "
                f"returns a new editor), or use Selection.{op}"
            )
        if not selection.indices:
            raise FasmBuildError(f"{op}: selection is empty, no anchor line")
        return selection.indices

    def commit(self) -> FasmFile:
        """Return the current immutable :class:`FasmFile`."""
        logger.debug("commit: {} line(s)", len(self._file))
        return self._file


class Selection:
    """Lines matched by :meth:`Editor.select`.

    Iterate over it to see the lines. Every change returns a new :class:`Editor`.
    """

    def __init__(self, editor: Editor, indices: tuple[int, ...]) -> None:
        self._editor = editor
        self._indices = indices
        self._index_set = frozenset(indices)

    def __len__(self) -> int:
        """Return the number of matched lines."""
        return len(self._indices)

    def __iter__(self) -> Iterator[FasmLine]:
        """Iterate over the matched lines."""
        lines = self._editor.file.lines
        return (lines[i] for i in self._indices)

    @property
    def indices(self) -> tuple[int, ...]:
        """The matched line indices, in file order."""
        return self._indices

    @property
    def editor(self) -> Editor:
        """The editor this selection was taken from (its indices index its file)."""
        return self._editor

    def set_value(self, value: int, *, fmt: ValueFormat | None = None) -> Editor:
        """Replace the value on every selected feature line.

        The written format is kept. A line without one gets hex with an address,
        else decimal. ``fmt`` overrides both.
        """

        def transform(line: FasmLine) -> FasmLine:
            feature = _require_feature(line, "set_value")
            if fmt is not None:
                chosen = fmt
            elif feature.value_format is not None:
                chosen = feature.value_format
            else:
                chosen = default_value_format(feature.address)
            new_feature = feature._replace(value=value, value_format=chosen)
            check_feature(new_feature)
            return line._replace(set_feature=new_feature)

        return self._apply(transform)

    def set_address(self, address: Address) -> Editor:
        """Replace the address on every selected feature line."""
        if not isinstance(address, Address):
            raise FasmBuildError(
                f"set_address expects an Address, got {type(address).__name__}"
            )

        def transform(line: FasmLine) -> FasmLine:
            feature = _require_feature(line, "set_address")
            new_feature = feature.with_address(address)
            check_feature(new_feature)
            return line._replace(set_feature=new_feature)

        return self._apply(transform)

    def rename(self, fn: Callable[[str], str]) -> Editor:
        """Map every selected feature name through ``fn`` (validated on output)."""

        def transform(line: FasmLine) -> FasmLine:
            feature = _require_feature(line, "rename")
            new_name = validate_feature_name(fn(feature.feature))
            return line._replace(set_feature=feature._replace(feature=new_name))

        return self._apply(transform)

    def add_annotation(self, name: str, value: str) -> Editor:
        """Add ``name = "value"`` to every selected line.

        Quotes and backslashes in ``value`` are escaped on output. A newline
        raises :class:`~fasm_toolkit.errors.FasmBuildError`.
        """
        validate_annotation_name(name)
        if "\n" in value or "\r" in value:
            raise FasmBuildError("annotation value must not contain a newline")
        annotation = Annotation.from_text(name, value)

        def transform(line: FasmLine) -> FasmLine:
            return line._replace(annotations=(*(line.annotations or ()), annotation))

        return self._apply(transform)

    def insert_before(self, lines: FasmLine | Iterable[FasmLine]) -> Editor:
        """Insert ``lines`` immediately before this selection's first line."""
        return self._editor.insert_before(self, lines)

    def insert_after(self, lines: FasmLine | Iterable[FasmLine]) -> Editor:
        """Insert ``lines`` immediately after this selection's last line."""
        return self._editor.insert_after(self, lines)

    def remove(self) -> Editor:
        """Drop every selected line, returning a new :class:`Editor`."""
        kept = tuple(
            line
            for i, line in enumerate(self._editor.file.lines)
            if i not in self._index_set
        )
        logger.debug("remove: dropped {} line(s)", len(self._index_set))
        return Editor(FasmFile(kept))

    def map(self, fn: Callable[[FasmLine], FasmLine]) -> Editor:
        """Apply an arbitrary ``FasmLine -> FasmLine`` to every selected line."""

        def transform(line: FasmLine) -> FasmLine:
            result = fn(line)
            if not isinstance(result, FasmLine):
                raise FasmBuildError(
                    f"map function must return a FasmLine, got {type(result).__name__}"
                )
            return result

        return self._apply(transform)

    def _apply(self, transform: Callable[[FasmLine], FasmLine]) -> Editor:
        new_lines = tuple(
            transform(line) if i in self._index_set else line
            for i, line in enumerate(self._editor.file.lines)
        )
        return Editor(FasmFile(new_lines))
