import json
import signal
import subprocess
import sys
from collections.abc import Generator
from contextlib import contextmanager
from pathlib import Path

import pytest

Json = dict[str, object]


class Server:
    """An editor's side of a `fasm-toolkit lsp` process."""

    def __init__(self, process: subprocess.Popen[bytes]) -> None:
        self.process = process

    def send(self, message: Json) -> None:
        assert self.process.stdin is not None
        body = json.dumps({"jsonrpc": "2.0", **message}).encode()
        self.process.stdin.write(b"Content-Length: %d\r\n\r\n%b" % (len(body), body))
        self.process.stdin.flush()

    def receive(self) -> Json:
        assert self.process.stdout is not None
        header = self.process.stdout.readline()
        assert header.startswith(b"Content-Length: "), header
        assert self.process.stdout.readline() == b"\r\n"
        return json.loads(self.process.stdout.read(int(header.split()[1])))

    def initialize(self) -> None:
        params = {"capabilities": {}}
        self.send({"id": 1, "method": "initialize", "params": params})
        assert self.receive()["id"] == 1
        self.send({"method": "initialized", "params": {}})


def command(*args: str) -> list[str]:
    return [sys.executable, "-m", "fasm_toolkit.cli", "lsp", *args]


@contextmanager
def serve(*args: str) -> Generator[Server]:
    pipe = subprocess.PIPE
    with subprocess.Popen(command(*args), stdin=pipe, stdout=pipe) as process:
        try:
            yield Server(process)
        finally:
            process.kill()


@pytest.mark.parametrize(
    ("database", "part", "site_type"),
    [("two-tile.bin", "part-1", "MIX"), ("source-first.bin", "part-b", "LUT4")],
)
def test_process_reports_a_fault_and_stops(
    tmp_path: Path, database: str, part: str, site_type: str
) -> None:
    text = f'fasmpp 2\ndesign d for "{part}"\ninst a = {site_type}(NONE) {{\n}}\n'
    document = {
        "uri": (tmp_path / "new.fasmpp").as_uri(),
        "languageId": "fasmpp",
        "version": 1,
        "text": text,
    }
    chipdb = Path(__file__).parent / "data" / database
    with serve("--chipdb", str(chipdb)) as server:
        server.initialize()
        params = {"textDocument": document}
        server.send({"method": "textDocument/didOpen", "params": params})
        found = server.receive()
        server.send({"id": 2, "method": "shutdown"})
        assert server.receive() == {"jsonrpc": "2.0", "id": 2, "result": None}
        server.send({"method": "exit"})
        assert server.process.wait(timeout=10) == 0
        assert server.process.stdout is not None
        assert server.process.stdout.read() == b""
    assert found["method"] == "textDocument/publishDiagnostics"
    assert isinstance(found["params"], dict)
    assert [fault["code"] for fault in found["params"]["diagnostics"]] == [
        "unknown-site"
    ]


@pytest.mark.skipif(sys.platform == "win32", reason="Windows has no SIGINT for a child")
def test_interrupt_stops_the_process() -> None:
    with serve() as server:
        server.initialize()
        assert server.receive()["method"] == "window/logMessage"
        server.process.send_signal(signal.SIGINT)
        assert server.process.wait(timeout=10) == -signal.SIGINT


@pytest.mark.parametrize(
    ("chipdb", "error"),
    [
        pytest.param(b"no database", "error: ", id="database"),
        pytest.param(None, "error: the editor broke the protocol", id="editor"),
    ],
)
def test_process_that_cannot_serve_fails(
    tmp_path: Path, chipdb: bytes | None, error: str
) -> None:
    args = []
    if chipdb is not None:
        path = tmp_path / "chip.bin"
        path.write_bytes(chipdb)
        args = ["--chipdb", str(path)]
    result = subprocess.run(command(*args), input=b"", capture_output=True, check=False)
    assert result.returncode == 1
    assert result.stdout == b""
    assert result.stderr.decode().startswith(error)
