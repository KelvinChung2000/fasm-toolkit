{
  lib,
  buildPythonPackage,
  cargo,
  loguru,
  pytest-mock,
  pytestCheckHook,
  rustPlatform,
  rustc,
  typer,
}:

buildPythonPackage {
  pname = "fasm-toolkit";
  version = (lib.importTOML ../Cargo.toml).workspace.package.version;
  pyproject = true;

  src = lib.fileset.toSource {
    root = ../.;
    fileset = lib.fileset.unions [
      ../Cargo.lock
      ../Cargo.toml
      ../LICENSE
      ../README.md
      ../crates
      ../examples
      ../pyproject.toml
      ../src
      ../tests
    ];
  };

  cargoDeps = rustPlatform.importCargoLock { lockFile = ../Cargo.lock; };

  nativeBuildInputs = [
    cargo
    rustPlatform.cargoSetupHook
    rustPlatform.maturinBuildHook
    rustc
  ];

  dependencies = [
    loguru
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
