"""Line types and FasmFile operations."""

import pytest

from fasm_toolkit import (
    Address,
    Annotation,
    FasmFile,
    FasmLine,
    FasmValidationError,
    SetFasmFeature,
    canonical_features,
    parse_string,
)


def test_address_width() -> None:
    assert Address(0).width == 1
    assert Address(5).width == 1
    assert Address(0, 7).width == 8
    assert Address(32, 63).width == 32


def test_address_rejects_negative() -> None:
    with pytest.raises(ValueError, match="non-negative"):
        Address(-1)


def test_address_rejects_high_below_low() -> None:
    with pytest.raises(ValueError, match="must be >="):
        Address(low=5, high=2)


@pytest.mark.parametrize(
    "feature",
    [
        SetFasmFeature("a", value=-1),
        SetFasmFeature("a", value=2),
        SetFasmFeature("a", start=-1),
        SetFasmFeature("a", end=3),
        SetFasmFeature("a", start=3, end=2),
        SetFasmFeature("a", start=0, end=1, value=4),
    ],
)
def test_malformed_feature_is_rejected_on_output(feature: SetFasmFeature) -> None:
    with pytest.raises(FasmValidationError):
        FasmFile((FasmLine(feature),)).to_string()
    with pytest.raises(FasmValidationError):
        list(canonical_features(feature))


def test_value_without_a_format_is_rejected_on_output() -> None:
    with pytest.raises(FasmValidationError, match="value_format"):
        FasmFile((FasmLine(SetFasmFeature("a", 0, 3, 10)),)).to_string()


def test_unescaped_annotation_is_rejected_on_output() -> None:
    with pytest.raises(FasmValidationError, match="from_text"):
        FasmFile((FasmLine(annotations=(Annotation("a", 'x"y'),)),)).to_string()


@pytest.mark.parametrize("address", [None, Address(3), Address(0, 7)])
def test_feature_address_round_trips(address: Address | None) -> None:
    assert SetFasmFeature("a", 1, 2).with_address(address).address == address


def test_set_feature_width_from_address() -> None:
    assert SetFasmFeature("a", 0, 7).width == 8
    assert SetFasmFeature("a").width == 1


def test_fasm_line_is_blank() -> None:
    assert FasmLine().is_blank
    assert not FasmLine(comment="x").is_blank
    assert not FasmLine(set_feature=SetFasmFeature("a")).is_blank


def test_fasm_file_sequence_protocol() -> None:
    file = parse_string("a\nb\nc")
    assert len(file) == 3
    assert file[0].set_feature.feature == "a"
    assert [line.set_feature.feature for line in file] == ["a", "b", "c"]
    assert file[1:] == parse_string("b\nc")
    assert file.index(file[2]) == 2


def test_features_iterates_set_features_only() -> None:
    file = parse_string("a\n# comment\nb")
    assert [f.feature for f in file.features()] == ["a", "b"]


def test_filter() -> None:
    file = parse_string("a\nb\nc")
    filtered = file.filter(lambda line: line.set_feature.feature != "b")
    assert [f.feature for f in filtered.features()] == ["a", "c"]


def test_with_feature_prefix() -> None:
    file = parse_string("CLB.x\nINT.y\nCLB.z")
    clb = file.with_feature_prefix("CLB")
    assert [f.feature for f in clb.features()] == ["CLB.x", "CLB.z"]


def test_without_comments_drops_resulting_blank_lines() -> None:
    file = parse_string("a # keep feature\n# pure comment")
    stripped = file.without_comments()
    assert stripped.to_string() == "a\n"


def test_without_annotations() -> None:
    file = parse_string('a { k = "v" }\n{ only = "annotation" }')
    stripped = file.without_annotations()
    assert stripped == parse_string("a")


def test_append_and_extend_are_immutable() -> None:
    file = FasmFile()
    one = file.append(FasmLine(set_feature=SetFasmFeature("a")))
    assert file.lines == ()
    assert one.to_string() == "a\n"
    two = one.extend((FasmLine(set_feature=SetFasmFeature("b")),))
    assert two.to_string() == "a\nb\n"


def test_to_string_and_canonical_bridges() -> None:
    file = parse_string("a[3:0] = 4'b1010")
    assert file.to_string() == "a[3:0] = 4'b1010\n"
    assert file.canonical().to_string() == "a[1]\na[3]\n"


def test_merged_bridge() -> None:
    file = parse_string("a[0] = 1\na[1] = 1")
    assert file.merged().to_string() == "a[1:0] = 2'b11\n"


def test_annotation_keeps_written_value_and_resolves_text() -> None:
    line = parse_string('feat { a = "x\\"y" }').lines[0]
    assert line.annotations[0].value == r"x\"y"
    assert line.annotations[0].text == 'x"y'
