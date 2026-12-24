"""Shared test fixtures."""

import importlib.util
from pathlib import Path
from types import ModuleType

ROOT = Path(__file__).parents[2]
DATA_DIR = ROOT / "tests" / "data"
EXAMPLES_DIR = ROOT / "examples"
EXAMPLES = ["blank.fasm", "comment.fasm", "feature_only.fasm", "many.fasm"]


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
