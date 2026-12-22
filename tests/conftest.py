"""Shared test fixtures."""

from pathlib import Path

import pytest

from fasm_toolkit import Device

DATA_DIR = Path(__file__).parent / "data"
EXAMPLES = ["blank.fasm", "comment.fasm", "feature_only.fasm", "many.fasm"]


@pytest.fixture
def data_dir() -> Path:
    return DATA_DIR


def example(name: str) -> Path:
    return DATA_DIR / name


@pytest.fixture
def chipdb() -> Path:
    """Two tiles of one chip tile type. ``SLICE_X2Y0.AQ`` reaches ``SLICE_X3Y0.AX``."""
    return DATA_DIR / "two-tile.bin"


@pytest.fixture
def device(chipdb: Path) -> Device:
    return Device.open(chipdb)


@pytest.fixture
def source_first_chipdb() -> Path:
    """Two tiles in a ring, with dots in the site names. It serves two parts."""
    return DATA_DIR / "source-first.bin"


@pytest.fixture
def source_first(source_first_chipdb: Path) -> Device:
    return Device.open(source_first_chipdb)
