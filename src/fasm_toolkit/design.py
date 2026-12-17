"""Parse FASM++, a superset of FASM that describes placed and routed designs."""

import re
from dataclasses import dataclass
from pathlib import Path

from lark import Lark, Token, Transformer, v_args
from lark.exceptions import LarkError
from lark.visitors import merge_transformers
from loguru import logger

from fasm_toolkit.device import Constant
from fasm_toolkit.errors import FasmSyntaxError, FasmValidationError
from fasm_toolkit.model import FasmLine
from fasm_toolkit.parser import LINE_TRANSFORMER

_VERSION = 1
_ESCAPED_CHARACTER = re.compile(r"\\(.)")


@dataclass(frozen=True, slots=True)
class Header:
    """The design's name and the part it targets."""

    name: str
    part: str


@dataclass(frozen=True, slots=True)
class Instance:
    """A site in use. ``lines`` name its features without the site's prefix."""

    name: str
    site_type: str
    site: str
    lines: tuple[FasmLine, ...]
    line: int


@dataclass(frozen=True, slots=True)
class Pin:
    """A pin of an instance."""

    instance: str
    name: str
    line: int


@dataclass(frozen=True, slots=True)
class Pip:
    """A PIP of a net, from ``source`` to ``destination`` inside ``tile``."""

    tile: str
    source: str
    destination: str
    line: int

    def __str__(self) -> str:
        """Return the PIP as a FASM++ file writes it."""
        return f"{self.tile} {self.source} -> {self.destination}"


@dataclass(frozen=True, slots=True)
class Net:
    """A routed net, driven by one pin or by the tie-offs of a constant."""

    name: str
    source: Pin | Constant
    sinks: tuple[Pin, ...]
    pips: tuple[Pip, ...]
    line: int


@dataclass(frozen=True, slots=True)
class Design:
    """A FASM++ file. A plain FASM file has no header and holds only lines."""

    header: Header | None
    items: tuple[FasmLine | Instance | Net, ...]


def _text(token: Token) -> str:
    return _ESCAPED_CHARACTER.sub(r"\1", token[1:-1])


def _line(token: Token) -> int:
    assert token.line is not None
    return token.line


@v_args(inline=True)
class _ToDesign(Transformer):
    def start(
        self, header: Header | None, *items: list[FasmLine] | Instance | Net
    ) -> Design:
        flat: list[FasmLine | Instance | Net] = []
        for item in items:
            if isinstance(item, list):
                flat.extend(item)
            else:
                flat.append(item)
        return Design(header=header, items=tuple(flat))

    def header(self, version: Token, name: Token, part: Token) -> Header:
        if int(version) != _VERSION:
            raise FasmValidationError(
                f"FASM++ version {version} is not supported, only {_VERSION}"
            )
        return Header(name=_text(name), part=_text(part))

    def instance(
        self, name: Token, site_type: Token, site: Token, *lines: list[FasmLine]
    ) -> Instance:
        return Instance(
            name=_text(name),
            site_type=str(site_type),
            site=str(site),
            lines=tuple(line for group in lines for line in group),
            line=_line(name),
        )

    def signal_net(self, name: Token, source: Pin, *body: Pin | Pip) -> Net:
        return self._net(name, source, body)

    def constant_net(self, name: Token, source: Token, *body: Pin | Pip) -> Net:
        return self._net(name, Constant(str(source)), body)

    def _net(
        self, name: Token, source: Pin | Constant, body: tuple[Pin | Pip, ...]
    ) -> Net:
        return Net(
            name=_text(name),
            source=source,
            sinks=tuple(item for item in body if isinstance(item, Pin)),
            pips=tuple(item for item in body if isinstance(item, Pip)),
            line=_line(name),
        )

    def outpin(self, instance: Token, name: Token) -> Pin:
        return Pin(instance=_text(instance), name=str(name), line=_line(name))

    inpin = outpin

    def pip(self, tile: Token, source: Token, destination: Token) -> Pip:
        return Pip(
            tile=str(tile),
            source=str(source),
            destination=str(destination),
            line=_line(tile),
        )


_PARSER = Lark.open_from_package(
    "fasm_toolkit",
    "fasmpp.lark",
    search_paths=["grammar"],
    parser="lalr",
    lexer="contextual",
    maybe_placeholders=True,
    transformer=merge_transformers(_ToDesign(), fasm=LINE_TRANSFORMER),
)


def parse_design(text: str) -> Design:
    """Parse FASM++ text. Raises FasmSyntaxError or FasmValidationError.

    Every FASM file is also a FASM++ file.
    """
    try:
        design = _PARSER.parse(text if text.endswith("\n") else text + "\n")
    except LarkError as exc:
        raise FasmSyntaxError(f"Parse error - {exc}") from exc
    except (FasmValidationError, ValueError) as exc:
        raise FasmValidationError(f"Parse error - {exc}") from exc
    assert isinstance(design, Design)
    logger.debug("Parsed {} FASM++ item(s)", len(design.items))
    return design


def parse_design_file(path: Path) -> Design:
    """Parse a UTF-8 FASM++ file. Raises as :func:`parse_design` does."""
    return parse_design(path.read_text(encoding="utf-8"))
