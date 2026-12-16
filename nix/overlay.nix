final: prev: {
  pythonPackagesExtensions = prev.pythonPackagesExtensions ++ [
    (pyfinal: _: { fasm-toolkit = pyfinal.callPackage ./package.nix { }; })
  ];

  fasm-toolkit = final.python3Packages.toPythonApplication final.python3Packages.fasm-toolkit;
}
