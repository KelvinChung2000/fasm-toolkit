"""Command line interface for fasm-toolkit."""

import json
import signal
import sys
from collections.abc import Generator
from contextlib import contextmanager
from dataclasses import asdict
from itertools import islice
from pathlib import Path
from typing import Annotated

import typer
from loguru import logger

from fasm_toolkit._native import Device, compile_file, format_text, serve_editor
from fasm_toolkit.compiler import (
    DesignError,
    Diagnostic,
    Occupancy,
    occupy,
    route_design,
    upgrade_design,
)
from fasm_toolkit.design import Design, Version, load_design, write_design
from fasm_toolkit.device import NodeId, PinDirection, PipId, PipKind
from fasm_toolkit.errors import (
    DeviceDatabaseError,
    FasmError,
    FasmLoadError,
    FasmSyntaxError,
    FasmValidationError,
)
from fasm_toolkit.lift import lift_design
from fasm_toolkit.macros import Hdl, anchors, stub
from fasm_toolkit.parser import parse_file
from fasm_toolkit.router import find_routes

app = typer.Typer(
    add_completion=False,
    help="Parse and manipulate FPGA Assembly (FASM) files.",
    no_args_is_help=True,
)
query_app = typer.Typer(
    help="List the PIPs around a wire, the routes between two pins, or the Bels where "
    "a macro fits.",
    no_args_is_help=True,
)
app.add_typer(query_app, name="query")

FileArg = Annotated[
    Path, typer.Argument(exists=True, dir_okay=False, help="FASM file to read.")
]
DesignArg = Annotated[
    Path, typer.Argument(exists=True, dir_okay=False, help="FASM++ file to read.")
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
ChipdbOpt = Annotated[
    Path,
    typer.Option(
        exists=True,
        dir_okay=False,
        help="nextpnr-himbaechel chip database with FASM names.",
    ),
]
TileArg = Annotated[str, typer.Argument(help="Tile, such as INT_R_X41Y50.")]
WireArg = Annotated[str, typer.Argument(help="Wire in the tile, such as IMUX1.")]

_INPUT_CODES: dict[type[FasmError], str] = {
    DeviceDatabaseError: "device-database",
    FasmLoadError: "load",
    FasmSyntaxError: "syntax",
    FasmValidationError: "invalid-text",
}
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
def format_command(
    file: Annotated[
        Path,
        typer.Argument(exists=True, dir_okay=False, help="FASM or FASM++ file."),
    ],
    check: Annotated[
        bool,
        typer.Option(
            "--check", help="Write nothing. Exit with code 1 if the file would change."
        ),
    ] = False,
) -> None:
    """Reformat a FASM or FASM++ file (normalised whitespace, preserved intent)."""
    with _exit_on_fasm_error():
        logger.info("Formatting {}", file)
        text = format_text(file.read_text(encoding="utf-8"))
    if not check:
        typer.echo(text, nl=False)
    elif text.encode() != file.read_bytes():
        logger.info("{} would change", file)
        raise typer.Exit(code=1)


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


def _fault_keys(items: list[tuple[str, object]]) -> dict[str, object]:
    """Leave out ``file`` for the main file, and ``via`` for a fault in no copy.

    ``version`` is only for the text of a fault.
    """
    return {
        key: str(value) if isinstance(value, Path) else value
        for key, value in items
        if key != "version" and (key not in {"file", "via"} or value)
    }


def _report(file: Path, faults: tuple[Diagnostic, ...], *, as_json: bool) -> None:
    """Print every fault to stderr, with its place or as one JSON array."""
    if as_json:
        found = [asdict(fault, dict_factory=_fault_keys) for fault in faults]
        typer.echo(json.dumps(found, indent=2), err=True)
        return
    for fault in faults:
        line = "" if fault.line is None else f":{fault.line}"
        place = f"{fault.file or file}{line}{fault.via_text}"
        typer.echo(f"{place}: {fault}", err=True)


@contextmanager
def _exit_on_faults(file: Path, *, as_json: bool) -> Generator[None]:
    """Report each fault of the FASM++ ``file`` and exit with code 1."""
    try:
        yield
    except DesignError as exc:
        _report(file, exc.diagnostics, as_json=as_json)
        raise typer.Exit(code=1) from exc
    except FasmError as exc:
        fault = Diagnostic(str(exc), line=None, code=_INPUT_CODES[type(exc)])
        _report(file, (fault,), as_json=as_json)
        raise typer.Exit(code=1) from exc


@app.command(name="compile")
def compile_command(
    file: DesignArg,
    chipdb: ChipdbOpt,
    as_json: Annotated[
        bool, typer.Option("--json", help="Write the faults to stderr as JSON.")
    ] = False,
) -> None:
    """Compile a FASM++ design to FASM, or list every fault in it."""
    with _exit_on_faults(file, as_json=as_json):
        device = Device.open(chipdb)
        text = compile_file(file, device=device)
    typer.echo(text, nl=False)


def _write(design: Design, *, device: Device) -> None:
    """Print ``design``, and each name that is new in its text to stderr."""
    written = write_design(design, device=device)
    for name, new_name in written.renamed:
        typer.echo(f"{name!r} is now {new_name!r}", err=True)
    typer.echo(written.text, nl=False)


@app.command()
def elaborate(file: DesignArg, chipdb: ChipdbOpt) -> None:
    """Write the flat design of a FASM++ version 2 file.

    It has no macros, functions, loops and imports. The gaps (~>) stay open. FASM and
    version 1 are flat already.
    """
    with _exit_on_faults(file, as_json=False):
        device = Device.open(chipdb)
        _write(load_design(file, device=device), device=device)


@app.command(name="route")
def route_command(
    file: DesignArg,
    chipdb: ChipdbOpt,
    net: Annotated[
        list[str] | None,
        typer.Option(
            metavar="PATTERN",
            help="Net to fill, with * for any text. Repeat it for more. [default: all]",
        ),
    ] = None,
) -> None:
    """Write the flat design of a FASM++ file with a path in each gap (~>).

    The file stays as it is. The output has no macros, functions, loops and imports.
    Each gap gets a free path with the fewest PIPs, in the order of the text. No net
    moves to make room, so the order can decide which gaps have a path.
    """
    with _exit_on_faults(file, as_json=False):
        device = Device.open(chipdb)
        design = load_design(file, device=device)
        _write(route_design(design, device=device, nets=net or ()), device=device)


@app.command(name="stub")
def stub_command(
    file: DesignArg,
    chipdb: ChipdbOpt,
    macros: Annotated[
        list[str],
        typer.Option(
            "--macro",
            metavar="MACRO",
            help="Macro of the file with its arguments, such as 'column<stage, 4>'. "
            "Repeat it for more.",
        ),
    ],
    verilog: Annotated[
        bool, typer.Option("--verilog", help="Write Verilog modules.")
    ] = False,
    vhdl: Annotated[bool, typer.Option("--vhdl", help="Write VHDL entities.")] = False,
) -> None:
    """Write a black box for a macro of a FASM++ file, to instantiate it in HDL.

    The macro must have one parameter, a Bel. column<stage, 4> gives column_stage_4.
    The ports are the names in its body for a pin or a wire that a net outside can
    join. An input that a net of the macro drives is not one of them.
    """
    if verilog == vhdl:
        raise typer.BadParameter("give one of --verilog and --vhdl")
    with _exit_on_faults(file, as_json=False):
        device = Device.open(chipdb)
        hdl = Hdl.VERILOG if verilog else Hdl.VHDL
        text = stub(file, macros, device=device, hdl=hdl)
    typer.echo(text, nl=False)


@app.command()
def upgrade(file: DesignArg, chipdb: ChipdbOpt) -> None:
    """Rewrite a FASM++ version 1 design as version 2, with paths and settings.

    Comments go. A name that version 2 does not allow changes, and stderr says to what.
    """
    with _exit_on_faults(file, as_json=False):
        device = Device.open(chipdb)
        design = load_design(file, device=device)
        _write(upgrade_design(design, device=device), device=device)


@app.command()
def lift(
    file: FileArg,
    chipdb: ChipdbOpt,
    part: Annotated[
        str | None,
        typer.Option(
            help="Part of the FASM. Needed if the FASM has no part annotation and the "
            "chip database serves more than one part."
        ),
    ] = None,
    name: Annotated[
        str, typer.Option(help="Name of the design in the FASM++ file.")
    ] = "top",
    version: Annotated[
        Version, typer.Option("--fasmpp", help="Version of FASM++ to write.")
    ] = Version.V2,
) -> None:
    """Lift FASM that nextpnr wrote to a FASM++ design."""
    with _exit_on_fasm_error():
        device = Device.open(chipdb)
        fasm = parse_file(file)
        try:
            design = lift_design(
                fasm, device=device, name=name, part=part, version=version
            )
        except DesignError as exc:
            raise FasmValidationError(
                "the lifted design does not compile. Pass --fasmpp 1 to see it in "
                f"version 1.\n{exc}"
            ) from exc
        _write(design, device=device)


def _print_pips(device: Device, pips: tuple[PipId, ...]) -> None:
    """Print each PIP as a path of FASM++ 2. A comment marks one without bits."""
    for pip in pips:
        kind = device.kind(pip)
        note = "" if kind is PipKind.PROGRAMMABLE else f"  # {kind.name.lower()}"
        typer.echo(f"{device.pip_name(pip).path}{note}")


def _open_node(chipdb: Path, *, tile: str, wire: str) -> tuple[Device, NodeId]:
    device = Device.open(chipdb)
    return device, device.node(device.wire(tile=device.tile(tile), name=wire))


@query_app.command()
def downhill(tile: TileArg, wire: WireArg, chipdb: ChipdbOpt) -> None:
    """List the PIPs that a wire can drive, in every tile that its node crosses."""
    with _exit_on_fasm_error():
        device, node = _open_node(chipdb, tile=tile, wire=wire)
        _print_pips(device, device.downhill(node))


@query_app.command()
def uphill(tile: TileArg, wire: WireArg, chipdb: ChipdbOpt) -> None:
    """List the PIPs that can drive a wire, in every tile that its node crosses."""
    with _exit_on_fasm_error():
        device, node = _open_node(chipdb, tile=tile, wire=wire)
        _print_pips(device, device.uphill(node))


@query_app.command(name="anchors")
def anchors_command(
    macro: Annotated[
        str,
        typer.Argument(
            help="Macro of the file with its arguments, such as 'column<stage, 4>'."
        ),
    ],
    file: DesignArg,
    chipdb: ChipdbOpt,
) -> None:
    """List the Bels where a macro of a FASM++ file has no fault, one on each line.

    The macro must have one parameter, a Bel. A gap (~>) does not leave a Bel out.
    """
    with _exit_on_faults(file, as_json=False):
        device = Device.open(chipdb)
        bels = anchors(macro, file, device=device)
    typer.echo("\n".join(map(device.site_name, bels)))


def _pin_node(
    device: Device, *, site: str, pin: str, direction: PinDirection
) -> NodeId:
    """Return the node of a pin, which must have ``direction``."""
    place = device.site(site)
    node = device.node(device.pin(site=place, name=pin))
    if not any(
        found.site == place and found.name == pin and found.direction is direction
        for found in device.pins(node)
    ):
        raise FasmValidationError(f"{site} {pin} is not an {direction.name.lower()}")
    return node


@query_app.command()
def route(
    source_site: Annotated[str, typer.Argument(help="Site that drives the net.")],
    source_pin: Annotated[str, typer.Argument(help="Its output pin, such as AQ.")],
    sink_site: Annotated[str, typer.Argument(help="Site to reach.")],
    sink_pin: Annotated[str, typer.Argument(help="Its input pin, such as A3.")],
    chipdb: ChipdbOpt,
    design: Annotated[
        Path | None,
        typer.Option(
            exists=True,
            dir_okay=False,
            help="FASM++ file to search. Wires and sites in use are avoided.",
        ),
    ] = None,
    count: Annotated[int, typer.Option(min=1, help="Most routes to list.")] = 1,
    max_pips: Annotated[int, typer.Option(min=1, help="Longest route.")] = 40,
) -> None:
    """List routes with the fewest PIPs from an output pin to an input pin.

    With --design, a route starts anywhere that the net already reaches. Without it,
    the device is empty. Delays are not known. PIPs that need features in other tiles,
    such as those of a clock network, are not searched.
    """
    with _exit_on_fasm_error():
        device = Device.open(chipdb)
        if design is None:
            occupancy = Occupancy(device)
        else:
            occupancy = occupy(load_design(design, device=device), device=device)
        source = _pin_node(
            device, site=source_site, pin=source_pin, direction=PinDirection.OUTPUT
        )
        sink = _pin_node(
            device, site=sink_site, pin=sink_pin, direction=PinDirection.INPUT
        )
        routes = find_routes(
            source=source, sink=sink, occupancy=occupancy, max_pips=max_pips
        )
        for number, pips in enumerate(islice(routes, count), start=1):
            typer.echo(f"# route {number}, {len(pips)} PIP(s)")
            _print_pips(device, pips)


@app.command()
def lsp(
    chipdb: Annotated[
        Path | None,
        typer.Option(
            exists=True,
            dir_okay=False,
            help="nextpnr-himbaechel chip database with FASM names. Without it, "
            "designs are not checked against a device.",
        ),
    ] = None,
) -> None:
    """Serve an editor with the Language Server Protocol, over stdin and stdout.

    The editor starts this command. It shows each fault of a FASM++ file as you type,
    and has colours, definitions, hover, completion and formatting.
    """
    with _exit_on_fasm_error():
        device = None if chipdb is None else Device.open(chipdb)
        signal.signal(signal.SIGINT, signal.SIG_DFL)
        serve_editor(device=device)


if __name__ == "__main__":  # pragma: no cover
    app()
