"""Turn features into configuration bits, for any architecture.

The caller supplies the feature database as a :data:`Resolver` and chooses the
type of a bit position, so nothing here depends on tiles, frames or a vendor.
"""

from collections.abc import (
    Callable,
    Collection,
    Hashable,
    Iterable,
    Iterator,
    Mapping,
)
from itertools import islice
from typing import Generic, NamedTuple, TypeAlias, TypeVar

from fasm_toolkit.emit import canonical_features
from fasm_toolkit.errors import FasmAssemblyError, UnknownFeatureError
from fasm_toolkit.model import SetFasmFeature

BitT = TypeVar("BitT", bound=Hashable)

_MAX_LISTED = 10


class FeatureBits(NamedTuple, Generic[BitT]):
    """The bit positions one feature bit sets and clears. Both may be empty."""

    set_bits: Collection[BitT] = ()
    """Positions the feature needs at one."""
    cleared_bits: Collection[BitT] = ()
    """Positions the feature needs at zero, e.g. the other select bits of a mux."""


class AssembledBits(NamedTuple, Generic[BitT]):
    """The bit positions a whole design sets and clears. They never overlap."""

    set_bits: frozenset[BitT]
    """Positions to write as one."""
    cleared_bits: frozenset[BitT]
    """Positions to write as zero. Only needed on an image that is not all zero."""


Resolver: TypeAlias = Callable[[str, int], FeatureBits[BitT]]
"""Maps a feature name and bit index to its bits.

The index is 0 for a feature without an address. Raise UnknownFeatureError with
the reason for a feature the database does not have. Equal arguments must give
equal bits.
"""


def _indexed_names(features: Iterable[SetFasmFeature]) -> Iterator[tuple[str, int]]:
    for feature in features:
        for bit in canonical_features(feature):
            yield bit.feature, bit.start or 0


def _unknown_message(reasons: Mapping[str, str]) -> str:
    listed = [
        f"  {feature}: {reason}"
        for feature, reason in islice(reasons.items(), _MAX_LISTED)
    ]
    if len(reasons) > _MAX_LISTED:
        listed.append(f"  and {len(reasons) - _MAX_LISTED} more")
    return "\n".join([f"{len(reasons)} unknown feature(s):", *listed])


def _conflict_message(
    features: Iterable[SetFasmFeature],
    resolve: Resolver[BitT],
    conflicts: Collection[BitT],
) -> str:
    users = [
        (f"{name}[{index}]", resolve(name, index))
        for name, index in _indexed_names(features)
    ]
    bit = next(bit for _, bits in users for bit in bits.set_bits if bit in conflicts)
    setter = next(name for name, bits in users if bit in bits.set_bits)
    clearer = next(name for name, bits in users if bit in bits.cleared_bits)
    return f"bit {bit!r} is set by {setter} and cleared by {clearer}"


def assemble(
    features: Iterable[SetFasmFeature], resolve: Resolver[BitT]
) -> AssembledBits[BitT]:
    """Resolve every set feature bit and collect the configuration bits.

    Feature bits with value zero are not resolved. Raises UnknownFeatureError
    listing the features ``resolve`` rejected with its reasons, or
    FasmAssemblyError for a bit that is both set and cleared.
    """
    features = tuple(features)
    set_bits: set[BitT] = set()
    cleared_bits: set[BitT] = set()
    unknown: dict[str, str] = {}
    for name, index in _indexed_names(features):
        try:
            bits = resolve(name, index)
        except UnknownFeatureError as error:
            unknown[f"{name}[{index}]"] = str(error)
            continue
        set_bits.update(bits.set_bits)
        cleared_bits.update(bits.cleared_bits)
    if unknown:
        raise UnknownFeatureError(_unknown_message(unknown))
    if conflicts := set_bits & cleared_bits:
        raise FasmAssemblyError(_conflict_message(features, resolve, conflicts))
    return AssembledBits(
        set_bits=frozenset(set_bits), cleared_bits=frozenset(cleared_bits)
    )
