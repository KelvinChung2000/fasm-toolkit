"""The interface of the ``fasm`` package, for code written against it.

Replace ``import fasm`` with ``import fasm_toolkit.old_fasm as fasm``. Lines are
converted to and from the types of :mod:`fasm_toolkit`, which does the work.
"""

from collections.abc import Iterable, Iterator

from fasm_toolkit.errors import FasmValidationError
from fasm_toolkit.old_fasm import output
from fasm_toolkit.old_fasm.model import (
    Annotation,
    FasmLine,
    SetFasmFeature,
    ValueFormat,
    from_old_feature,
    from_old_line,
    to_old_feature,
)
from fasm_toolkit.old_fasm.parser import parse_fasm_filename, parse_fasm_string

__all__ = [
    "Annotation",
    "FasmLine",
    "SetFasmFeature",
    "ValueFormat",
    "canonical_features",
    "fasm_line_to_string",
    "fasm_tuple_to_string",
    "fasm_value_to_str",
    "output",
    "parse_fasm_filename",
    "parse_fasm_string",
    "set_feature_to_str",
    "set_feature_width",
]


def fasm_value_to_str(value: int, width: int, value_format: ValueFormat) -> str:
    """Render a value in the requested format and bit width."""
    return value_format.render(value, width=width)


def set_feature_width(set_feature: SetFasmFeature) -> int:
    """Return the number of bits a feature addresses."""
    return from_old_feature(set_feature).width


def canonical_features(set_feature: SetFasmFeature) -> Iterator[SetFasmFeature]:
    """Yield one width-one, value-one feature per set bit."""
    return map(to_old_feature, from_old_feature(set_feature).canonical_bits())


def set_feature_to_str(
    set_feature: SetFasmFeature, check_if_canonical: bool = False
) -> str:
    """Render a feature assignment, e.g. ``a[3:0] = 4'b1010``.

    Raises FasmValidationError if the text could not represent the feature, or
    if ``check_if_canonical`` is set and the feature is not canonical.
    """
    feature = from_old_feature(set_feature)
    feature.checked_width()
    if check_if_canonical and (
        feature.high is not None or feature.low == 0 or feature.value_format is not None
    ):
        raise FasmValidationError(f"feature is not canonical: {set_feature}")
    return feature.to_string()


def fasm_line_to_string(fasm_line: FasmLine, canonical: bool = False) -> Iterator[str]:
    """Yield the line as text, or one string per set bit when ``canonical``."""
    line = from_old_line(fasm_line)
    if not canonical:
        yield line.to_string()
    elif line.feature is not None:
        for bit in line.feature.canonical_bits():
            yield bit.to_string()


def fasm_tuple_to_string(model: Iterable[FasmLine], canonical: bool = False) -> str:
    """Return the lines as FASM text, sorted and unique when ``canonical``."""
    if not canonical:
        return "\n".join(from_old_line(line).to_string() for line in model) + "\n"
    texts = {text for line in model for text in fasm_line_to_string(line, canonical)}
    return "\n".join(sorted(texts)) + "\n"
