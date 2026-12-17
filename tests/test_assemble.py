"""Turning features into configuration bits."""

import pytest

from fasm_toolkit import (
    AssembledBits,
    FasmAssemblyError,
    FasmValidationError,
    FeatureBits,
    SetFasmFeature,
    UnknownFeatureError,
    assemble,
    parse_string,
)

DATABASE: dict[tuple[str, int], FeatureBits[int]] = {
    ("T.INIT", 0): FeatureBits(set_bits=[10]),
    ("T.INIT", 1): FeatureBits(set_bits=[11]),
    ("T.INIT", 2): FeatureBits(set_bits=[12]),
    ("T.MUX.A", 0): FeatureBits(set_bits=[0], cleared_bits=[1]),
    ("T.MUX.B", 0): FeatureBits(set_bits=[1], cleared_bits=[0]),
    ("T.SHARED", 0): FeatureBits(set_bits=[0, 2]),
    ("T.WIRE", 0): FeatureBits(),
}


def resolve(name: str, index: int) -> FeatureBits[int]:
    try:
        return DATABASE[name, index]
    except KeyError as error:
        raise UnknownFeatureError("not in DATABASE") from error


@pytest.mark.parametrize(
    ("text", "set_bits", "cleared_bits"),
    [
        pytest.param("", set(), set(), id="empty"),
        pytest.param("T.MUX.A", {0}, {1}, id="sets-and-clears"),
        pytest.param("T.INIT[2:0] = 3'b101", {10, 12}, set(), id="range"),
        pytest.param("T.INIT[2:1] = 2'b10", {12}, set(), id="range-offset"),
        pytest.param("T.INIT[1]", {11}, set(), id="single-bit"),
        pytest.param("T.MUX.A = 0", set(), set(), id="zero-value"),
        pytest.param("T.WIRE", set(), set(), id="no-bits"),
        pytest.param("T.MUX.A\nT.SHARED", {0, 2}, {1}, id="agreeing-overlap"),
        pytest.param("T.MUX.A\nT.MUX.A", {0}, {1}, id="repeated"),
    ],
)
def test_assemble_collects_bits(
    text: str, set_bits: set[int], cleared_bits: set[int]
) -> None:
    assembled = assemble(parse_string(text).features(), resolve)
    assert assembled == AssembledBits(
        set_bits=frozenset(set_bits), cleared_bits=frozenset(cleared_bits)
    )


def test_bit_position_can_be_any_hashable() -> None:
    def resolve_by_tile(name: str, index: int) -> FeatureBits[tuple[str, int]]:
        tile, _, _ = name.partition(".")
        return FeatureBits(set_bits=[(tile, index)])

    features = parse_string("X0Y0.A[3]\nX1Y0.A").features()
    assert assemble(features, resolve_by_tile).set_bits == {("X0Y0", 3), ("X1Y0", 0)}


@pytest.mark.parametrize("text", ["T.MUX.A\nT.MUX.B", "T.MUX.A\nT.WIRE\nT.MUX.B"])
def test_conflict_names_both_features(text: str) -> None:
    message = r"bit 0 is set by T\.MUX\.A\[0\] and cleared by T\.MUX\.B\[0\]"
    with pytest.raises(FasmAssemblyError, match=message):
        assemble(parse_string(text).features(), resolve)


@pytest.mark.parametrize(
    ("text", "message"),
    [
        (
            "T.NO\nT.WIRE\nU.NO[4]",
            "2 unknown feature(s):\n"
            "  T.NO[0]: not in DATABASE\n"
            "  U.NO[4]: not in DATABASE",
        ),
        ("T.NO\nT.NO", "1 unknown feature(s):\n  T.NO[0]: not in DATABASE"),
        (
            "T.NO[11:0] = 12'hFFF",
            "\n".join(
                [
                    "12 unknown feature(s):",
                    *(f"  T.NO[{index}]: not in DATABASE" for index in range(10)),
                    "  and 2 more",
                ]
            ),
        ),
    ],
)
def test_unknown_features_are_reported_together(text: str, message: str) -> None:
    with pytest.raises(UnknownFeatureError) as exc_info:
        assemble(parse_string(text).features(), resolve)
    assert str(exc_info.value) == message


def test_malformed_feature_is_rejected() -> None:
    with pytest.raises(FasmValidationError):
        assemble([SetFasmFeature("T.MUX.A", start=None, end=3)], resolve)
