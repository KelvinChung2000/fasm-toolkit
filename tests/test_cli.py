"""CLI behaviour via Typer's test runner."""

from pathlib import Path

import pytest
from typer.testing import CliRunner

from fasm_toolkit.cli import app

runner = CliRunner()


def _write(tmp_path: Path, text: str) -> Path:
    file = tmp_path / "in.fasm"
    file.write_text(text)
    return file


@pytest.mark.parametrize(
    ("text", "formatted"),
    [
        ("a[3:0]   =   4'b1010\n", "a[3:0] = 4'b1010\n"),
        (
            'fasmpp 1 # a\ndesign "d" part "p"# b\nnet "n"{\n outpin "i" O\n'
            ' pip T A->B # c\n\n inpin "j" I\n} # d\n',
            'fasmpp 1 # a\ndesign "d" part "p" # b\n\nnet "n" {\n  outpin "i" O\n'
            '  inpin "j" I\n  pip T A -> B # c\n} # d\n',
        ),
        (
            'fasmpp 2\ndesign d for "p"\ni= X {\n A="O6" # a\n # b\n} # c\n'
            "n=[i.O->T/A->T/B , 1'b0~>i.D]\nprohibit( region(T,U) )\n",
            'fasmpp 2\ndesign d for "p"\n\ni = X {\n  A = "O6" # a\n  # b\n} # c\n'
            "n = [i.O -> T/A -> T/B, 1'b0 ~> i.D]\nprohibit(region(T, U))\n",
        ),
        (
            'fasmpp 2\ndesign d for "p"\nimport "no/such/file"as x # a\n\n'
            "macro m<M:Macro,N:Int>(at:Bel<S>){ # b\n# c\n\nfor i in 0..N{\n"
            "p[i]=M(at~+(0,i)) # d\nif i>0{\np[i-1].q~>p[i].d\n}\n}\n} # e\n",
            'fasmpp 2\ndesign d for "p"\n\nimport "no/such/file" as x # a\n\n'
            "macro m<M: Macro, N: Int>(at: Bel<S>) { # b\n  # c\n\n"
            "  for i in 0..N {\n    p[i] = M(at ~+ (0, i)) # d\n    if i > 0 {\n"
            "      p[i - 1].q ~> p[i].d\n    }\n  }\n} # e\n",
        ),
    ],
    ids=["FASM", "version 1", "version 2", "program"],
)
def test_format_command(tmp_path: Path, text: str, formatted: str) -> None:
    file = _write(tmp_path, text)
    for given, exit_code in ((text, 1), (formatted, 0)):
        file.write_text(given)
        result = runner.invoke(app, ["format", str(file)])
        assert (result.exit_code, result.stdout) == (0, formatted)
        result = runner.invoke(app, ["format", "--check", str(file)])
        assert (result.exit_code, result.output) == (exit_code, "")


def test_format_check_sees_the_line_ends(tmp_path: Path) -> None:
    file = tmp_path / "in.fasm"
    file.write_bytes(b"a\r\n")
    assert runner.invoke(app, ["format", "--check", str(file)]).exit_code == 1


def test_canonicalize_command(tmp_path: Path) -> None:
    file = _write(tmp_path, "a[3:0] = 4'b1010\n")
    result = runner.invoke(app, ["canonicalize", str(file)])
    assert result.exit_code == 0
    assert result.stdout == "a[1]\na[3]\n"


def test_merge_command(tmp_path: Path) -> None:
    file = _write(tmp_path, "a[0] = 1\na[1] = 1\n")
    result = runner.invoke(app, ["merge", str(file)])
    assert result.exit_code == 0
    assert result.stdout == "a[1:0] = 2'b11\n"


def test_parse_command_dumps_ir(tmp_path: Path) -> None:
    file = _write(tmp_path, "feat\n")
    result = runner.invoke(app, ["parse", str(file)])
    assert result.exit_code == 0
    assert "FasmFeature" in result.stdout


def test_missing_file_is_an_error() -> None:
    result = runner.invoke(app, ["format", "/no/such/file.fasm"])
    assert result.exit_code != 0


def test_merge_conflict_reports_error_without_traceback(tmp_path: Path) -> None:
    file = _write(tmp_path, "A[0] = 1\nA[0] = 0\n")
    result = runner.invoke(app, ["merge", str(file)])
    assert result.exit_code == 1
    assert "error:" in result.output
    assert "Traceback" not in result.output


def test_parse_error_reports_and_exits_nonzero(tmp_path: Path) -> None:
    file = _write(tmp_path, "a[3\n")
    result = runner.invoke(app, ["format", str(file)])
    assert result.exit_code == 1
    assert result.stdout == ""
    assert "error: Parse error" in result.stderr
