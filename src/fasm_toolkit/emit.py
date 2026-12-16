"""Write FASM lines as text.

The default form keeps value formats, annotations and comments. The canonical
form has one line per set bit, sorted and without duplicates.
"""

import re
from collections.abc import Iterable, Iterator

from fasm_toolkit.errors import FasmValidationError
from fasm_toolkit.model import Annotation, FasmLine, SetFasmFeature, ValueFormat

__all__ = [
    "canonical_features",
    "fasm_line_to_string",
    "fasm_tuple_to_string",
    "fasm_value_to_str",
    "set_feature_to_str",
    "set_feature_width",
]

_ANNOTATION_VALUE = re.compile(r'(?:[^"\\\n]|\\["\\])*')


def fasm_value_to_str(value: int, width: int, value_format: ValueFormat) -> str:
    """Render a value in the requested format and bit width."""
    match value_format:
        case ValueFormat.PLAIN:
            return str(value)
        case ValueFormat.VERILOG_HEX:
            return f"{width}'h{value:X}"
        case ValueFormat.VERILOG_DECIMAL:
            return f"{width}'d{value}"
        case ValueFormat.VERILOG_OCTAL:
            return f"{width}'o{value:o}"
        case ValueFormat.VERILOG_BINARY:
            return f"{width}'b{value:b}"


def set_feature_width(set_feature: SetFasmFeature) -> int:
    """Return the number of bits a feature addresses."""
    return set_feature.width


def canonical_features(set_feature: SetFasmFeature) -> Iterator[SetFasmFeature]:
    """Yield one width-one, value-one feature per set bit."""
    set_feature.checked_width()
    base = set_feature.start or 0
    for offset in range(set_feature.value.bit_length()):
        if set_feature.value >> offset & 1:
            yield SetFasmFeature(set_feature.feature, base + offset or None)


def set_feature_to_str(
    set_feature: SetFasmFeature, check_if_canonical: bool = False
) -> str:
    """Render a feature assignment, e.g. ``a[3:0] = 4'b1010``.

    Raises FasmValidationError if the text could not represent the feature, or
    if ``check_if_canonical`` is set and the feature is not canonical.
    """
    name, start, end, value, value_format = set_feature
    width = set_feature.checked_width()
    if check_if_canonical and (
        end is not None or start == 0 or value_format is not None
    ):
        raise FasmValidationError(f"feature is not canonical: {set_feature}")
    if end is not None:
        name += f"[{end}:{start}]"
    elif start is not None:
        name += f"[{start}]"
    if value_format is not None:
        return f"{name} = {fasm_value_to_str(value, width, value_format)}"
    if value != 1:
        raise FasmValidationError(f"value {value} needs a value_format: {set_feature}")
    return name


def _annotation_to_str(annotation: Annotation) -> str:
    name, value = annotation
    if _ANNOTATION_VALUE.fullmatch(value) is None:
        raise FasmValidationError(
            f"annotation {name} has an unescaped value {value!r}; "
            f"build it with Annotation.from_text()"
        )
    return f'{name} = "{value}"'


def fasm_line_to_string(fasm_line: FasmLine, canonical: bool = False) -> Iterator[str]:
    """Yield the line as text, or one string per set bit when ``canonical``."""
    set_feature, annotations, comment = fasm_line
    if canonical:
        if set_feature is not None:
            yield from map(set_feature_to_str, canonical_features(set_feature))
        return
    parts: list[str] = []
    if set_feature is not None:
        parts.append(set_feature_to_str(set_feature))
    if annotations:
        parts.append(f"{{ {', '.join(map(_annotation_to_str, annotations))} }}")
    if comment is not None:
        parts.append(f"#{comment}")
    yield " ".join(parts)


def fasm_tuple_to_string(model: Iterable[FasmLine], canonical: bool = False) -> str:
    """Return the lines as FASM text, sorted and unique when ``canonical``."""
    lines = (
        text
        for line in model
        for text in fasm_line_to_string(line, canonical=canonical)
    )
    return "\n".join(sorted(set(lines)) if canonical else lines) + "\n"
