"""Errors raised by fasm_toolkit. All derive from :class:`FasmError`."""


class FasmError(Exception):
    """Base class for all errors raised while parsing or transforming FASM."""


class FasmSyntaxError(FasmError):
    """Raised when the input does not conform to the FASM grammar."""


class FasmValidationError(FasmError, ValueError):
    """Raised when input parses but breaks a semantic rule (e.g. a too-wide value).

    It is a ``ValueError``, as the matching errors of the ``fasm`` package are.
    """


class FasmLoadError(FasmError):
    """Raised when a FASM++ file, or one that it includes, cannot be loaded.

    The file cannot be read, includes itself, or is included and is not version 2.
    """


class FasmMergeError(FasmError):
    """Raised when features cannot merge (e.g. a bit is both set and cleared)."""


class FasmBuildError(FasmError):
    """Raised when the builder or editor is misused, e.g. for an invalid name."""


class DeviceDatabaseError(FasmError):
    """Raised when a chip database is malformed, or has no FASM names that fit it."""


class LanguageServerError(FasmError):
    """Raised when the language server stops before the editor tells it to."""


class UnknownNameError(FasmError):
    """Raised when a device has nothing of the given name, such as a tile or a part."""


class UndocumentedPipError(FasmError):
    """Raised when a PIP exists but the chip database has no feature for it."""


class UnroutableError(FasmError):
    """Raised when no route joins two pins within the limit."""


class UnsupportedSiteError(FasmError):
    """Raised when the features of a site, or of a route through it, are not known."""
