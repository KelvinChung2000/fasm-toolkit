"""Errors raised by fasm_toolkit. All derive from :class:`FasmError`."""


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


class FasmAssemblyError(FasmError):
    """Raised when one feature sets a configuration bit that another clears."""


class UnknownFeatureError(FasmError):
    """Raised for a feature that the resolver's database does not have."""
