"""Run the example scripts and check their demonstrated behaviour holds.

Keeps the examples honest: if the eDSL surface changes in a way that breaks a
documented example, this fails.
"""

import pytest
from conftest import load_example

from fasm_toolkit import parse_string


def test_generate_example_emits_parseable_fasm() -> None:
    text = load_example("01_generate.py").main()
    parsed = parse_string(text)
    assert parse_string(parsed.to_string()) == parsed
    assert "TILE_X1Y1.ROUTING.JUMP[3:0] = 4'b11" in text
    assert "TILE_X0Y0.MUX.OUT_SEL" in text


def test_edit_example_changes_only_intended_lines() -> None:
    text = load_example("02_edit.py").main()
    assert "TILE_X0Y0.LUT.INIT[15:0] = 16'h0" in text
    assert "BLOCK_A.LUT.INIT[15:0] = 16'h1234" in text
    assert "TILE_X1Y0" not in text
    assert 'reviewed = "yes"' in text
    assert "# --- block A ---" in text
    assert "# end of configuration" in text
    assert "# power-on configuration" in text


def test_fasm_names_example_prints_the_features_of_a_pip() -> None:
    text = load_example("03_add_fasm_names.py").main()
    assert text == "X0Y0.O.OUT\nX0Y0.A.FF.BYPASS\nX0Y0.OUT.DRIVE\n"


@pytest.mark.parametrize("name", ["01_generate.py", "02_edit.py"])
def test_example_main_returns_text(name: str) -> None:
    assert isinstance(load_example(name).main(), str)
