"""Command line interface for fasm-toolkit."""

import sys
from collections.abc import Generator
from contextlib import contextmanager
from pathlib import Path
from typing import Annotated

import typer
from loguru import logger

from fasm_toolkit.compiler import compile_design
from fasm_toolkit.design import parse_design_file
from fasm_toolkit.errors import DesignError, FasmError, FasmValidationError
from fasm_toolkit.parser import parse_file
from fasm_toolkit.prjxray import PrjxrayDevice

app = typer.Typer(
    add_completion=False,
    help="Parse and manipulate FPGA Assembly (FASM) files.",
    no_args_is_help=True,
)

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


@app.command(name="compile")
def compile_command(
    file: Annotated[
        Path, typer.Argument(exists=True, dir_okay=False, help="FASM++ file to read.")
    ],
    database: Annotated[
        Path,
        typer.Option(
            exists=True,
            file_okay=False,
            help="Family directory of a prjxray-db checkout, such as artix7.",
        ),
    ],
) -> None:
    """Compile a FASM++ design to FASM, or list every fault in it."""
    with _exit_on_fasm_error():
        design = parse_design_file(file)
        if design.header is None:
            raise FasmValidationError(f"{file} has no design statement to name a part")
        device = PrjxrayDevice.load(database, part=design.header.part)
        try:
            text = compile_design(design, device=device).to_string()
        except DesignError as exc:
            for fault in exc.diagnostics:
                place = file if fault.line is None else f"{file}:{fault.line}"
                typer.echo(f"{place}: {fault.message}", err=True)
            raise typer.Exit(code=1) from exc
    typer.echo(text, nl=False)


if __name__ == "__main__":  # pragma: no cover
    app()
