"""Errors raised by fasm_toolkit. All derive from :class:`FasmError`."""

from dataclasses import dataclass


class FasmError(Exception):
    """Base class for all errors raised while parsing or transforming FASM."""


class FasmSyntaxError(FasmError):
    """Raised when the input does not conform to the FASM grammar."""


class FasmValidationError(FasmError):
    """Raised when input parses but breaks a semantic rule (e.g. a too-wide value)."""


class FasmMergeError(FasmError):
    """Raised when features cannot merge (e.g. a bit is both set and cleared)."""


class FasmBuildError(FasmError):
    """Raised when the builder or editor is misused, e.g. for an invalid name."""


class DeviceDatabaseError(FasmError):
    """Raised when a device database is malformed."""


class UnknownNameError(FasmError):
    """Raised when a device has no tile, wire, PIP or feature of the given name."""


class UndocumentedPipError(FasmError):
    """Raised when a PIP exists but its database has no feature for it."""


class UnsupportedSiteError(FasmError):
    """Raised when the features of a site, or of a route through it, are not known."""


@dataclass(frozen=True, slots=True)
class Diagnostic:
    """One fault in a design. ``line`` is None if only the feature is known."""

    message: str
    line: int | None


class DesignError(FasmError):
    """Raised when a FASM++ design does not compile. Lists every fault found."""

    def __init__(self, diagnostics: tuple[Diagnostic, ...]) -> None:
        self.diagnostics = diagnostics
        super().__init__(
            "\n".join(
                d.message if d.line is None else f"line {d.line}: {d.message}"
                for d in diagnostics
            )
        )
