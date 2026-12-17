"""Devices read from a Project X-Ray database."""

import json
import lzma
import os
from pathlib import Path

import pytest
from conftest import DATA_DIR

from fasm_toolkit import (
    Device,
    DeviceDatabaseError,
    PipKind,
    PrjxrayDevice,
    SetFasmFeature,
    TileFeature,
    UndocumentedPipError,
    UnknownNameError,
    parse_string,
)

_DATABASE = os.environ.get("PRJXRAY_ARTIX7_DB")


def _pip(source: str, destination: str, *, directional: bool = True) -> dict[str, str]:
    return {
        "src_wire": source,
        "dst_wire": destination,
        "is_directional": "1" if directional else "0",
    }


@pytest.fixture
def database(tmp_path: Path) -> Path:
    tile_type = {
        "wires": dict.fromkeys(["A", "B", "C", "VCC", "LONG0", "LONG1"]),
        "pips": {
            "select": _pip("A", "B"),
            "fixed": _pip("B", "C"),
            "pullup": _pip("VCC", "B"),
            "hint": _pip("A", "C"),
            "unmapped": _pip("VCC", "C"),
            "long": _pip("LONG0", "LONG1", directional=False),
        },
    }
    alias = {"type": "INT", "start_offset": 1, "sites": {}}
    grid = {
        "INT_X0Y0": {"type": "INT", "bits": {"CLB_IO_CLK": {"words": 2}}},
        "HALF_X0Y1": {
            "type": "HALF",
            "bits": {"CLB_IO_CLK": {"words": 1, "alias": alias}},
        },
    }
    files = {
        "tile_type_INT.json": json.dumps(tile_type),
        "tile_type_HALF.json": json.dumps(tile_type),
        "fabric/tilegrid.json": json.dumps(grid),
        "segbits_int.db": (
            "INT.B.A 00_01 !00_02\n"
            "INT.LONG1.LONG0 00_03\n"
            "INT.LONG0.LONG1 00_04\n"
            "INT.LUT.INIT[00] 00_05\n"
            "INT.LUT.INIT[01] 00_06\n"
            "INT.FF.ZINI 00_40\n"
        ),
        "ppips_int.db": "INT.C.B always\nINT.B.VCC default\nINT.C.A hint\n",
    }
    (tmp_path / "fabric").mkdir()
    for name, text in files.items():
        (tmp_path / name).write_text(text, encoding="utf-8")
    return tmp_path


@pytest.fixture
def device(database: Path) -> Device:
    return PrjxrayDevice.load(database, fabric="fabric")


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
    feature = device.feature(pip)
    assert device.kind(pip) is kind
    assert feature == SetFasmFeature(f"INT_X0Y0.{destination}.{source}")
    assert device.resolve(feature) == pip


def test_undocumented_pip_has_no_feature(device: Device) -> None:
    tile = device.tile("INT_X0Y0")
    pip = device.pip(
        source=device.wire(tile=tile, name="VCC"),
        destination=device.wire(tile=tile, name="C"),
    )
    assert device.kind(pip) is PipKind.UNDOCUMENTED
    with pytest.raises(UndocumentedPipError, match=r"INT_X0Y0\.C\.VCC"):
        device.feature(pip)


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
    tile = device.tile(feature.feature.partition(".")[0])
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
    ("file", "row"),
    [("ppips_int.db", "INT.C.B sometimes\n"), ("segbits_int.db", "OTHER.B.A 00_01\n")],
)
def test_malformed_database_is_rejected(database: Path, file: str, row: str) -> None:
    (database / file).write_text(row, encoding="utf-8")
    with pytest.raises(DeviceDatabaseError, match=file):
        PrjxrayDevice.load(database, fabric="fabric")


def test_unknown_pip_direction_is_rejected(database: Path) -> None:
    path = database / "tile_type_INT.json"
    text = path.read_text(encoding="utf-8")
    path.write_text(text.replace('"is_directional": "0"', '"is_directional": 0'))
    with pytest.raises(DeviceDatabaseError, match="is_directional"):
        PrjxrayDevice.load(database, fabric="fabric")


@pytest.mark.skipif(_DATABASE is None, reason="PRJXRAY_ARTIX7_DB is not set")
@pytest.mark.parametrize("design", ["blinky-digilent-arty", "sonata-linux"])
def test_every_feature_of_a_design_resolves(design: str) -> None:
    assert _DATABASE is not None
    device = PrjxrayDevice.load(Path(_DATABASE), fabric="xc7a50t")
    path = DATA_DIR / "openxc7" / f"{design}.fasm.xz"
    features = parse_string(lzma.decompress(path.read_bytes()).decode()).features()
    for feature in features:
        target = device.resolve(feature)
        if not isinstance(target, TileFeature):
            assert device.feature(target).feature == feature.feature
