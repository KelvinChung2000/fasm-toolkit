"""Edit existing FASM. Run with ``uv run python examples/02_edit.py``."""

from fasm_toolkit import FasmBuilder, FasmLine, edit, parse_string

DESIGN = (
    "# power-on configuration\n"
    "TILE_X0Y0.LUT.INIT[15:0] = 16'hABCD\n"
    "TILE_X0Y0.MUX.OUT_SEL\n"
    "TILE_X1Y0.LUT.INIT[15:0] = 16'h1234\n"
    'TILE_X1Y0.MUX.OUT_SEL { net = "clk" }\n'
)


def main() -> str:
    """Run the edit demo and return the resulting FASM text."""
    file = parse_string(DESIGN)

    out = (
        edit(file)
        .select(prefix="TILE_X0Y0.LUT")
        .set_value(0)
        .select(has_annotation="net")
        .add_annotation("reviewed", "yes")
        .select(prefix="TILE_X1Y0")
        .rename(lambda name: name.replace("TILE_X1Y0", "BLOCK_A"))
        .commit()
    )

    out = (
        edit(out)
        .select(name="BLOCK_A.LUT.INIT")
        .insert_before(FasmLine(comment=" --- block A ---"))
        .commit()
    )

    trailer = FasmBuilder().comment(" end of configuration").build()
    out = edit(out).append(trailer).commit()

    return out.to_string()


if __name__ == "__main__":
    print(main(), end="")
