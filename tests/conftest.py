"""Shared test fixtures."""

import json
from pathlib import Path

import pytest

from fasm_toolkit import Device, PrjxrayDevice

DATA_DIR = Path(__file__).parent / "data"
EXAMPLES = ["blank.fasm", "comment.fasm", "feature_only.fasm", "many.fasm"]


@pytest.fixture
def data_dir() -> Path:
    return DATA_DIR


def example(name: str) -> Path:
    return DATA_DIR / name


_OUTPUT_PINS = {"HARD0", "HARD1", "O", "AQ", "A"}


def _pip(source: str, destination: str, *, directional: bool = True) -> dict[str, str]:
    return {
        "src_wire": source,
        "dst_wire": destination,
        "is_directional": "1" if directional else "0",
    }


def _site(
    prefix: str, site_type: str, *, x: int = 0, **pins: str | None
) -> dict[str, object]:
    return {
        "prefix": prefix,
        "type": site_type,
        "x_coord": x,
        "y_coord": 0,
        "site_pins": {
            name: None
            if wire is None
            else {"wire": wire, "res" if name in _OUTPUT_PINS else "cap": "0.0"}
            for name, wire in pins.items()
        },
    }


@pytest.fixture
def database(tmp_path: Path) -> Path:
    """Write a two-tile database. ``SLICE_X2Y0.AQ`` reaches ``SLICE_X3Y0.AX``."""
    tile_type = {
        "wires": dict.fromkeys(
            ["A", "B", "C", "GND", "VCC", "LONG0", "LONG1"]
            + ["CLK_IN", "CLK_OUT", "SPINE", "LUT_IN", "LUT_OUT"]
        ),
        "pips": {
            "select": _pip("A", "B"),
            "fixed": _pip("B", "C"),
            "pullup": _pip("VCC", "B"),
            "ground": _pip("GND", "B"),
            "hint": _pip("A", "C"),
            "unmapped": _pip("VCC", "C"),
            "long": _pip("LONG0", "LONG1", directional=False),
            "buffer": _pip("CLK_IN", "CLK_OUT"),
            "lut": _pip("LUT_IN", "LUT_OUT"),
            "clock": _pip("LUT_OUT", "CLK_IN"),
            "spine": _pip("CLK_OUT", "SPINE"),
        },
        "sites": [
            _site("TIEOFF", "TIEOFF", HARD0="GND", HARD1="VCC"),
            _site("BUFHCE", "BUFHCE", I="CLK_IN", O="CLK_OUT"),
            _site("SLICE", "SLICEL", AQ="A", NC=None),
            _site("SLICE", "SLICEL", x=1, AX="C", A1="LUT_IN", A="LUT_OUT"),
        ],
    }
    alias = {"type": "INT", "start_offset": 1, "sites": {}}
    grid = {
        "INT_X0Y0": {
            "type": "INT",
            "bits": {"CLB_IO_CLK": {"words": 2}},
            "grid_x": 0,
            "grid_y": 1,
            "sites": {
                "TIEOFF_X0Y0": "TIEOFF",
                "BUFHCE_X1Y13": "BUFHCE",
                "SLICE_X2Y0": "SLICEL",
                "SLICE_X3Y0": "SLICEL",
            },
        },
        "HALF_X0Y1": {
            "type": "HALF",
            "bits": {"CLB_IO_CLK": {"words": 1, "alias": alias}},
            "grid_x": 0,
            "grid_y": 0,
            "sites": {},
        },
    }
    connection = {
        "tile_types": ["INT", "HALF"],
        "grid_deltas": [0, -1],
        "wire_pairs": [["LONG1", "LONG0"]],
    }
    files = {
        "mapping/parts.yaml": "part-1:\n  device: chip\n",
        "mapping/devices.yaml": "chip:\n  fabric: fabric\n",
        "tile_type_INT.json": json.dumps(tile_type),
        "tile_type_HALF.json": json.dumps(tile_type),
        "fabric/tilegrid.json": json.dumps(grid),
        "fabric/tileconn.json": json.dumps([connection]),
        "segbits_int.db": (
            "INT.B.A 00_01 !00_02\n"
            "INT.B.GND 00_07\n"
            "INT.LONG1.LONG0 00_03\n"
            "INT.LONG0.LONG1 00_04\n"
            "INT.SPINE.CLK_OUT 00_13\n"
            "INT.LUT.INIT[00] 00_05\n"
            "INT.LUT.INIT[01] 00_06\n"
            "INT.FF.ZINI 00_40\n"
            "INT.SLICEL_X0.AFF.ZINI 00_08\n"
            "INT.SLICEL_X1.ALUT.INIT[00] 00_09\n"
            "INT.SLICEL_X1.ALUT.INIT[01] 00_10\n"
            "INT.BUFHCE.BUFHCE_X1Y1.IN_USE 00_11\n"
            "INT.BUFHCE.BUFHCE_X1Y1.ZINV_CE 00_12\n"
        ),
        "ppips_int.db": (
            "INT.C.B always\n"
            "INT.B.VCC default\n"
            "INT.C.A hint\n"
            "INT.CLK_IN.LUT_OUT always\n"
        ),
    }
    for name, text in files.items():
        path = tmp_path / name
        path.parent.mkdir(exist_ok=True)
        path.write_text(text, encoding="utf-8")
    return tmp_path


@pytest.fixture
def device(database: Path) -> Device:
    return PrjxrayDevice.load(database, part="part-1")
