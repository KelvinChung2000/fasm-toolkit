"""Shared test fixtures."""

import importlib.util
from pathlib import Path
from types import ModuleType

import pytest

from fasm_toolkit import Design, Device, load_design

DATA_DIR = Path(__file__).parent / "data"
EXAMPLES_DIR = Path(__file__).parent.parent / "examples"
EXAMPLES = ["blank.fasm", "comment.fasm", "feature_only.fasm", "many.fasm"]


@pytest.fixture
def data_dir() -> Path:
    return DATA_DIR


def example(name: str) -> Path:
    return DATA_DIR / name


def load_example(name: str) -> ModuleType:
    path = EXAMPLES_DIR / name
    spec = importlib.util.spec_from_file_location(path.stem, path)
    assert spec is not None
    assert spec.loader is not None
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def load_text(text: str, *, folder: Path, device: Device) -> Design:
    """Write ``text`` to a file of ``folder`` and load it on ``device``."""
    path = folder / "top.fasmpp"
    path.write_text(text, encoding="utf-8")
    return load_design(path, device=device)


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
