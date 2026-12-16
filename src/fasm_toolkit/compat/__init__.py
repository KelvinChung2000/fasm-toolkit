"""Parse and print FASM through the interface of the reference ``fasm`` package.

Import it as ``from fasm_toolkit import compat as fasm``. Errors are
:class:`FasmError` subclasses whose message starts with ``Parse error``.
"""

from collections.abc import Iterable, Iterator
from pathlib import Path

from fasm_toolkit.compat import output
from fasm_toolkit.compat.model import (
    _NATIVE_FORMAT,
    Annotation,
    FasmLine,
    SetFasmFeature,
    ValueFormat,
    _to_line,
)
from fasm_toolkit.emit import feature_value_to_string
from fasm_toolkit.errors import FasmError
from fasm_toolkit.ir import FeatureValue
from fasm_toolkit.parser import _parse_lines, _read_file

__all__ = [
    "Annotation",
    "FasmError",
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


def parse_fasm_string(s: str) -> list[FasmLine]:
    """Parse FASM text into a list of :class:`FasmLine` tuples."""
    try:
        return list(map(_to_line, _parse_lines(s)))
    except FasmError as exc:
        raise type(exc)(f"Parse error - {exc}") from exc


def parse_fasm_filename(filename: str | Path) -> list[FasmLine]:
    """Parse a UTF-8 FASM file into a list of :class:`FasmLine` tuples."""
    return parse_fasm_string(_read_file(filename))


def fasm_value_to_str(value: int, width: int, value_format: ValueFormat) -> str:
    """Render a FASM value in the requested format and bit width."""
    return feature_value_to_string(
        FeatureValue(value, _NATIVE_FORMAT[value_format]), width
    )


def set_feature_width(set_feature: SetFasmFeature) -> int:
    """Return the number of bits addressed by a feature."""
    if set_feature.end is None:
        return 1
    assert set_feature.start is not None
    assert 0 <= set_feature.start <= set_feature.end
    return set_feature.end - set_feature.start + 1


def _checked_width(feature: SetFasmFeature) -> int:
    width = set_feature_width(feature)
    assert 0 <= feature.value < 1 << width, feature
    return width


def canonical_features(set_feature: SetFasmFeature) -> Iterator[SetFasmFeature]:
    """Yield one width-one, value-one feature per set bit."""
    _checked_width(set_feature)
    base = set_feature.start or 0
    for offset in range(set_feature.value.bit_length()):
        if set_feature.value >> offset & 1:
            yield SetFasmFeature(
                feature=set_feature.feature,
                start=base + offset or None,
                end=None,
                value=1,
                value_format=None,
            )


def set_feature_to_str(
    set_feature: SetFasmFeature, check_if_canonical: bool = False
) -> str:
    """Render a feature, optionally checking the canonical address and format."""
    feature = set_feature
    width = _checked_width(feature)
    if check_if_canonical:
        assert feature.end is None
        assert feature.start != 0
        assert feature.value_format is None
    out = feature.feature
    if feature.end is not None:
        out += f"[{feature.end}:{feature.start}]"
    elif feature.start is not None:
        out += f"[{feature.start}]"
    if feature.value_format is not None:
        out += " = " + fasm_value_to_str(feature.value, width, feature.value_format)
    return out


def fasm_line_to_string(fasm_line: FasmLine, canonical: bool = False) -> Iterator[str]:
    """Yield the line as text, or one string per set bit when ``canonical``."""
    if canonical:
        if fasm_line.set_feature is not None:
            yield from map(
                set_feature_to_str, canonical_features(fasm_line.set_feature)
            )
        return
    parts: list[str] = []
    if fasm_line.set_feature is not None:
        parts.append(set_feature_to_str(fasm_line.set_feature))
    if fasm_line.annotations:
        body = ", ".join(f'{a.name} = "{a.value}"' for a in fasm_line.annotations)
        parts.append(f"{{ {body} }}")
    if fasm_line.comment is not None:
        parts.append(f"#{fasm_line.comment}")
    yield " ".join(parts)


def fasm_tuple_to_string(model: Iterable[FasmLine], canonical: bool = False) -> str:
    """Return the FASM text of ``model``, sorted and unique when ``canonical``."""
    lines = [
        text
        for line in model
        for text in fasm_line_to_string(line, canonical=canonical)
    ]
    if canonical:
        lines = sorted(set(lines))
    return "\n".join(lines) + "\n"
