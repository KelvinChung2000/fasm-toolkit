"""Command line interface for fasm-toolkit."""

import json
import sys
from collections.abc import Generator
from contextlib import contextmanager
from dataclasses import asdict
from pathlib import Path
from typing import Annotated

import typer
from loguru import logger

from fasm_toolkit.compiler import DesignError, Diagnostic, compile_design
from fasm_toolkit.design import parse_design_file
from fasm_toolkit.device import Device, NodeId, PipId, PipKind
from fasm_toolkit.errors import FasmError, FasmValidationError
from fasm_toolkit.lift import lift_design
from fasm_toolkit.parser import parse_file
from fasm_toolkit.prjxray import PrjxrayDevice

app = typer.Typer(
    add_completion=False,
    help="Parse and manipulate FPGA Assembly (FASM) files.",
    no_args_is_help=True,
)
query_app = typer.Typer(
    help="List the PIPs around a wire of a device.", no_args_is_help=True
)
app.add_typer(query_app, name="query")

FileArg = Annotated[
    Path, typer.Argument(exists=True, dir_okay=False, help="FASM file to read.")
]
VerboseOpt = Annotated[
    int,
    typer.Option(
        "--verbose",
        "-v",
        count=True,
        help="Increase log verbosity to stderr (-v for info, -vv for debug).",
    ),
]
DatabaseOpt = Annotated[
    Path,
    typer.Option(
        exists=True,
        file_okay=False,
        help="Family directory of a prjxray-db checkout, such as artix7.",
    ),
]
PartOpt = Annotated[str, typer.Option(help="Part, such as xc7a35tcsg324-1.")]
TileArg = Annotated[str, typer.Argument(help="Tile, such as INT_R_X41Y50.")]
WireArg = Annotated[str, typer.Argument(help="Wire in the tile, such as IMUX1.")]

_LOG_LEVELS = {0: "WARNING", 1: "INFO"}


def _configure_logging(verbose: int) -> None:
    """Route library logging to stderr at a level chosen by ``--verbose``."""
    logger.remove()
    logger.add(
        sys.stderr,
        level=_LOG_LEVELS.get(verbose, "DEBUG"),
        format="<level>{level: <8}</level> | {message}",
    )
    logger.enable("fasm_toolkit")


@app.callback()
def main(verbose: VerboseOpt = 0) -> None:
    """Parse and manipulate FPGA Assembly (FASM) files."""
    _configure_logging(verbose)


@contextmanager
def _exit_on_fasm_error() -> Generator[None]:
    """Print a FasmError to stderr and exit with code 1."""
    try:
        yield
    except FasmError as exc:
        typer.echo(f"error: {exc}", err=True)
        raise typer.Exit(code=1) from exc


@app.command(name="format")
def format_command(file: FileArg) -> None:
    """Reformat a FASM file (normalised whitespace, preserved intent)."""
    with _exit_on_fasm_error():
        fasm_file = parse_file(file)
        logger.info("Formatting {} ({} line(s))", file, len(fasm_file))
        text = fasm_file.to_string()
    typer.echo(text, nl=False)


@app.command()
def canonicalize(file: FileArg) -> None:
    """Emit the canonical form: one set bit per line, sorted and de-duplicated."""
    with _exit_on_fasm_error():
        fasm_file = parse_file(file)
        logger.info("Canonicalizing {}", file)
        text = fasm_file.to_string(canonical=True)
    typer.echo(text, nl=False)


@app.command()
def merge(file: FileArg) -> None:
    """Group, merge bit ranges, and sort for tidy non-canonical output."""
    with _exit_on_fasm_error():
        fasm_file = parse_file(file)
        logger.info("Merging {}", file)
        text = fasm_file.merged().to_string()
    typer.echo(text, nl=False)


@app.command()
def parse(file: FileArg) -> None:
    """Parse and print each line as a Python object, for inspection."""
    with _exit_on_fasm_error():
        fasm_file = parse_file(file)
    typer.echo("\n".join(map(repr, fasm_file)))


def _report(file: Path, faults: tuple[Diagnostic, ...], *, as_json: bool) -> None:
    """Print every fault to stderr, with its place or as one JSON array."""
    if as_json:
        typer.echo(json.dumps([asdict(fault) for fault in faults], indent=2), err=True)
        return
    for fault in faults:
        place = file if fault.line is None else f"{file}:{fault.line}"
        typer.echo(f"{place}: {fault}", err=True)


@app.command(name="compile")
def compile_command(
    file: Annotated[
        Path, typer.Argument(exists=True, dir_okay=False, help="FASM++ file to read.")
    ],
    database: DatabaseOpt,
    as_json: Annotated[
        bool, typer.Option("--json", help="Write the faults to stderr as JSON.")
    ] = False,
) -> None:
    """Compile a FASM++ design to FASM, or list every fault in it."""
    try:
        design = parse_design_file(file)
        if design.header is None:
            raise FasmValidationError("no design statement names a part")
        device = PrjxrayDevice.load(database, part=design.header.part)
        text = compile_design(design, device=device).to_string()
    except DesignError as exc:
        _report(file, exc.diagnostics, as_json=as_json)
        raise typer.Exit(code=1) from exc
    except FasmError as exc:
        _report(file, (Diagnostic(message=str(exc), line=None),), as_json=as_json)
        raise typer.Exit(code=1) from exc
    typer.echo(text, nl=False)


@app.command()
def lift(
    file: FileArg,
    database: DatabaseOpt,
    part: PartOpt,
    name: Annotated[
        str, typer.Option(help="Name of the design in the FASM++ file.")
    ] = "top",
) -> None:
    """Lift FASM that nextpnr wrote to a FASM++ design."""
    with _exit_on_fasm_error():
        device = PrjxrayDevice.load(database, part=part)
        text = lift_design(parse_file(file), device=device, name=name).to_string()
    typer.echo(text, nl=False)


def _print_pips(device: Device, pips: tuple[PipId, ...]) -> None:
    """Print each PIP as a FASM++ statement. A comment marks one without bits."""
    for pip in pips:
        kind = device.kind(pip)
        note = "" if kind is PipKind.PROGRAMMABLE else f"  # {kind.name.lower()}"
        typer.echo(f"pip {device.pip_name(pip)}{note}")


def _open_node(
    database: Path, *, part: str, tile: str, wire: str
) -> tuple[Device, NodeId]:
    device = PrjxrayDevice.load(database, part=part)
    return device, device.node(device.wire(tile=device.tile(tile), name=wire))


@query_app.command()
def downhill(
    tile: TileArg, wire: WireArg, database: DatabaseOpt, part: PartOpt
) -> None:
    """List the PIPs that a wire can drive, in every tile that its node crosses."""
    with _exit_on_fasm_error():
        device, node = _open_node(database, part=part, tile=tile, wire=wire)
        _print_pips(device, device.downhill(node))


@query_app.command()
def uphill(tile: TileArg, wire: WireArg, database: DatabaseOpt, part: PartOpt) -> None:
    """List the PIPs that can drive a wire, in every tile that its node crosses."""
    with _exit_on_fasm_error():
        device, node = _open_node(database, part=part, tile=tile, wire=wire)
        _print_pips(device, device.uphill(node))


if __name__ == "__main__":  # pragma: no cover
    app()
