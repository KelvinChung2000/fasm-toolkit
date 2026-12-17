{
  lib,
  buildPythonPackage,
  hatch-vcs,
  hatchling,
  lark,
  loguru,
  pytest-mock,
  pytestCheckHook,
  pyyaml,
  typer,
}:

let
  versionMatch = builtins.match ".*__version__ = \"([0-9.]+)\".*" (
    builtins.readFile ../src/fasm_toolkit/__init__.py
  );
  version = builtins.head versionMatch;
in
buildPythonPackage {
  pname = "fasm-toolkit";
  inherit version;
  pyproject = true;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../LICENSE
      ../README.md
      ../examples
      ../pyproject.toml
      ../src
      ../tests
    ];
  };

  env.SETUPTOOLS_SCM_PRETEND_VERSION = version;

  build-system = [
    hatch-vcs
    hatchling
  ];

  dependencies = [
    lark
    loguru
    pyyaml
    typer
  ];

  nativeCheckInputs = [
    pytest-mock
    pytestCheckHook
  ];

  pythonImportsCheck = [ "fasm_toolkit" ];

  meta = {
    description = "FPGA Assembly (FASM) parser and manipulation toolkit";
    homepage = "https://github.com/KelvinChung2000/fasm-toolkit";
    license = lib.licenses.asl20;
    mainProgram = "fasm-toolkit";
  };
}
