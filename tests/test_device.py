"""Devices read from a chip database."""

from pathlib import Path

import pytest

from fasm_toolkit import (
    Constant,
    Device,
    DeviceDatabaseError,
    FasmFeature,
    PinDirection,
    PipKind,
    TileFeature,
    UndocumentedPipError,
    UnknownNameError,
    UnsupportedSiteError,
    parse_string,
)
from fasm_toolkit.chipdb import Lut, LutOutput, Setting, Word


@pytest.mark.parametrize(
    ("source", "destination", "kind"),
    [
        ("A", "B", PipKind.PROGRAMMABLE),
        ("LONG0", "LONG1", PipKind.PROGRAMMABLE),
        ("LONG1", "LONG0", PipKind.PROGRAMMABLE),
        ("B", "C", PipKind.ALWAYS),
        ("VCC", "B", PipKind.DEFAULT),
        ("A", "C", PipKind.HINT),
    ],
)
def test_pip_feature_resolves_to_the_same_pip(
    device: Device, source: str, destination: str, kind: PipKind
) -> None:
    tile = device.tile("INT_X0Y0")
    pip = device.pip(
        source=device.wire(tile=tile, name=source),
        destination=device.wire(tile=tile, name=destination),
    )
    (feature,) = device.configuration(pip)
    assert device.kind(pip) is kind
    assert feature == FasmFeature(f"INT_X0Y0.{destination}.{source}")
    assert device.resolve(feature) == pip


def test_undocumented_pip_has_no_configuration(device: Device) -> None:
    tile = device.tile("INT_X0Y0")
    pip = device.pip(
        source=device.wire(tile=tile, name="VCC"),
        destination=device.wire(tile=tile, name="C"),
    )
    assert device.kind(pip) is PipKind.UNDOCUMENTED
    with pytest.raises(UndocumentedPipError, match="INT_X0Y0 VCC -> C"):
        device.configuration(pip)


@pytest.mark.parametrize(
    ("source", "destination"),
    [(("INT_X0Y0", "B"), ("INT_X0Y0", "A")), (("INT_X0Y0", "A"), ("HALF_X0Y1", "B"))],
)
def test_missing_pip_is_rejected(
    device: Device, source: tuple[str, str], destination: tuple[str, str]
) -> None:
    (source_tile, source_wire), (other_tile, other_wire) = source, destination
    with pytest.raises(UnknownNameError, match="no PIP from"):
        device.pip(
            source=device.wire(tile=device.tile(source_tile), name=source_wire),
            destination=device.wire(tile=device.tile(other_tile), name=other_wire),
        )


@pytest.mark.parametrize(
    ("text", "name"),
    [
        ("INT_X0Y0.FF.ZINI", "FF.ZINI"),
        ("INT_X0Y0.LUT.INIT[1:0] = 2'b11", "LUT.INIT"),
        ("INT_X0Y0.LUT.INIT[1]", "LUT.INIT"),
        ("HALF_X0Y1.FF.ZINI", "FF.ZINI"),
    ],
)
def test_configuration_feature_resolves(device: Device, text: str, name: str) -> None:
    (feature,) = parse_string(text).features()
    tile = device.tile(feature.name.partition(".")[0])
    assert device.resolve(feature) == TileFeature(tile=tile, name=name)


@pytest.mark.parametrize(
    ("text", "message"),
    [
        ("INT_X9Y9.FF.ZINI", "no tile"),
        ("INT_X0Y0.FF.TYPO", "no feature"),
        ("INT_X0Y0.C.VCC", "no feature"),
        ("INT_X0Y0.LUT.INIT[2:0] = 3'b1", "no bit 2"),
        ("HALF_X0Y1.LUT.INIT[0]", "no feature"),
    ],
)
def test_unknown_feature_is_rejected(device: Device, text: str, message: str) -> None:
    (feature,) = parse_string(text).features()
    with pytest.raises(UnknownNameError, match=message):
        device.resolve(feature)


@pytest.mark.parametrize(
    ("kept", "message"),
    [
        (slice(0), "too small"),
        (slice(8, None), "magic"),
        (slice(-8), "no FASM section"),
    ],
    ids=["empty", "no chip data", "no FASM section"],
)
def test_malformed_chipdb_is_rejected(
    chipdb: Path, tmp_path: Path, kept: slice, message: str
) -> None:
    path = tmp_path / "chipdb.bin"
    path.write_bytes(chipdb.read_bytes()[kept])
    with pytest.raises(DeviceDatabaseError, match=f"{path}.*{message}"):
        Device.open(path)


def test_chipdb_with_another_section_version_is_rejected(
    chipdb: Path, tmp_path: Path
) -> None:
    file = bytearray(chipdb.read_bytes())
    trailer = len(file) - 16
    length = int.from_bytes(file[trailer : trailer + 8], "little")
    file[trailer - length] = 1
    path = tmp_path / "chipdb.bin"
    path.write_bytes(file)
    message = "has version 1, and this release reads version 2. Regenerate the chip"
    with pytest.raises(DeviceDatabaseError, match=f"{path}.*{message}"):
        Device.open(path)


def test_missing_chipdb_is_an_os_error(tmp_path: Path) -> None:
    path = tmp_path / "chipdb.bin"
    with pytest.raises(FileNotFoundError, match=str(path)):
        Device.open(path)


def test_device_lists_its_parts(device: Device, source_first: Device) -> None:
    assert device.parts == ("part-1",)
    assert source_first.parts == ("part-a", "part-b")


@pytest.mark.parametrize(
    ("first", "second", "joined"),
    [
        (("INT_X0Y0", "LONG1"), ("HALF_X0Y1", "LONG0"), True),
        (("INT_X0Y0", "LONG0"), ("HALF_X0Y1", "LONG0"), False),
        (("INT_X0Y0", "A"), ("INT_X0Y0", "B"), False),
    ],
)
def test_wires_joined_across_tiles_share_a_node(
    device: Device, first: tuple[str, str], second: tuple[str, str], joined: bool
) -> None:
    nodes = {
        device.node(device.wire(tile=device.tile(tile), name=wire))
        for tile, wire in (first, second)
    }
    assert (len(nodes) == 1) is joined


@pytest.mark.parametrize(
    ("wire", "downhill", "uphill"),
    [
        (
            "B",
            ["INT_X0Y0 B -> C"],
            ["INT_X0Y0 A -> B", "INT_X0Y0 VCC -> B", "INT_X0Y0 GND -> B"],
        ),
        (
            "LONG1",
            ["HALF_X0Y1 LONG0 -> LONG1", "INT_X0Y0 LONG1 -> LONG0"],
            ["HALF_X0Y1 LONG1 -> LONG0", "INT_X0Y0 LONG0 -> LONG1"],
        ),
        ("LUT_OUT", ["INT_X0Y0 LUT_OUT -> CLK_IN"], ["INT_X0Y0 LUT_IN -> LUT_OUT"]),
        ("SPINE", [], ["INT_X0Y0 CLK_OUT -> SPINE"]),
    ],
)
def test_node_lists_its_pips_in_every_tile(
    device: Device, wire: str, downhill: list[str], uphill: list[str]
) -> None:
    node = device.node(device.wire(tile=device.tile("INT_X0Y0"), name=wire))
    names = [str(device.pip_name(pip)) for pip in device.downhill(node)]
    assert sorted(names) == sorted(downhill)
    names = [str(device.pip_name(pip)) for pip in device.uphill(node)]
    assert sorted(names) == sorted(uphill)


@pytest.mark.parametrize(
    ("wire", "constant"), [("GND", Constant.GND), ("VCC", Constant.VCC), ("A", None)]
)
def test_tie_off(device: Device, wire: str, constant: Constant | None) -> None:
    tile = device.tile("INT_X0Y0")
    assert device.tie_off(device.wire(tile=tile, name=wire)) is constant


def test_site_names_its_pins_and_features(device: Device) -> None:
    site = device.site("BUFHCE_X1Y13")
    tile = device.tile("INT_X0Y0")
    assert device.site_type(site) == "BUFHCE"
    assert device.pin(site=site, name="I") == device.wire(tile=tile, name="CLK_IN")
    feature = device.site_feature(site=site, name="IN_USE")
    assert feature == "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE"


@pytest.mark.parametrize(
    ("wire", "pins"),
    [
        ("A", [("SLICE_X2Y0", "AQ", PinDirection.OUTPUT)]),
        ("C", [("SLICE_X3Y0", "AX", PinDirection.INPUT)]),
        ("LONG0", []),
    ],
)
def test_node_lists_its_site_pins(
    device: Device, wire: str, pins: list[tuple[str, str, PinDirection]]
) -> None:
    node = device.node(device.wire(tile=device.tile("INT_X0Y0"), name=wire))
    found = device.pins(node)
    assert [(device.site_name(p.site), p.name, p.direction) for p in found] == pins


@pytest.mark.parametrize(
    ("name", "expected"),
    [
        ("INT_X0Y0.SLICEL_X1.ALUT.INIT", ("SLICE_X3Y0", "ALUT.INIT")),
        ("INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE", ("BUFHCE_X1Y13", "IN_USE")),
        ("INT_X0Y0.LUT.INIT", None),
    ],
)
def test_site_feature_is_found_by_its_full_name(
    device: Device, name: str, expected: tuple[str, str] | None
) -> None:
    found = device.find_site_feature(name)
    assert expected == (found and (device.site_name(found.site), found.name))


def test_unknown_site_names_are_rejected(device: Device) -> None:
    with pytest.raises(UnknownNameError, match="no site"):
        device.site("SLICE_X9Y9")
    with pytest.raises(UnknownNameError, match="no routable pin 'NC'"):
        device.pin(site=device.site("SLICE_X2Y0"), name="NC")
    with pytest.raises(UnsupportedSiteError, match="TIEOFF"):
        device.site_feature(site=device.site("TIEOFF_X0Y0"), name="ANY")


def test_site_lists_its_luts(device: Device, source_first: Device) -> None:
    site = device.site("SLICE_X3Y0")
    lut = Lut(
        name="ALUT",
        init="INT_X0Y0.SLICEL_X1.ALUT.INIT",
        outputs=(
            LutOutput(name="O6", inputs=("A1", "A2")),
            LutOutput(name="O5", inputs=("A1",)),
            LutOutput(name="HIGH", inputs=("A1",), first_bit=2),
        ),
    )
    assert device.luts(site) == (lut,)
    assert device.lut(site=site, name="ALUT") == lut
    (lut,) = source_first.luts(source_first.site("X1Y0.A"))
    assert lut.init == "X1Y0.A.INIT"
    assert lut.outputs == (LutOutput(name="O", inputs=("I0", "I1", "I2", "I3")),)


def test_site_lists_its_settings(device: Device, source_first: Device) -> None:
    site = device.site("SLICE_X2Y0")
    mux = Setting(
        name="AFFMUX",
        value={
            "NONE": (),
            "O6": ("INT_X0Y0.SLICEL_X0.AFFMUX.O6",),
            "O5": ("INT_X0Y0.SLICEL_X0.AFFMUX.O5",),
        },
    )
    assert [setting.name for setting in device.settings(site)] == ["AFF.ZINI", "AFFMUX"]
    assert device.setting(site=site, name="AFFMUX") == mux
    init = source_first.setting(site=source_first.site("X1Y0.A"), name="INIT")
    assert init == Setting(name="INIT", value=Word("X1Y0.A.INIT"))


def test_unknown_lut_or_setting_is_rejected(device: Device) -> None:
    site = device.site("SLICE_X2Y0")
    with pytest.raises(UnknownNameError, match="SLICE_X2Y0 has no LUT 'ALUT'"):
        device.lut(site=site, name="ALUT")
    with pytest.raises(UnknownNameError, match="SLICE_X2Y0 has no setting 'BFFMUX'"):
        device.setting(site=site, name="BFFMUX")


@pytest.mark.parametrize(
    ("source", "destination", "site", "features"),
    [
        ("A", "B", None, ["INT_X0Y0.B.A"]),
        (
            "CLK_IN",
            "CLK_OUT",
            "BUFHCE_X1Y13",
            [
                "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.IN_USE",
                "INT_X0Y0.BUFHCE.BUFHCE_X1Y1.ZINV_CE",
            ],
        ),
    ],
)
def test_pip_configuration(
    device: Device,
    source: str,
    destination: str,
    site: str | None,
    features: list[str],
) -> None:
    tile = device.tile("INT_X0Y0")
    ends = tuple(device.wire(tile=tile, name=name) for name in (source, destination))
    pip = device.pip(source=ends[0], destination=ends[1])
    assert device.endpoints(pip) == ends
    assert device.site_through(pip) == (None if site is None else device.site(site))
    assert [f.name for f in device.configuration(pip)] == features


def test_unknown_route_through_is_rejected(device: Device) -> None:
    tile = device.tile("INT_X0Y0")
    pip = device.pip(
        source=device.wire(tile=tile, name="LUT_IN"),
        destination=device.wire(tile=tile, name="LUT_OUT"),
    )
    with pytest.raises(UnsupportedSiteError, match="SLICE_X3Y0 from A1 to A"):
        device.configuration(pip)
