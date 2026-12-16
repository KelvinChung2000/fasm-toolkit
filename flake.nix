{
  description = "FPGA Assembly (FASM) parser and manipulation toolkit";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-26.11";

  outputs =
    { self, nixpkgs }:
    let
      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
      ];
      forEachSystem =
        perSystem:
        nixpkgs.lib.genAttrs systems (
          system: perSystem (nixpkgs.legacyPackages.${system}.extend self.overlays.default)
        );
    in
    {
      overlays.default = import ./nix/overlay.nix;

      packages = forEachSystem (pkgs: {
        default = pkgs.fasm-toolkit;
      });

      checks = forEachSystem (pkgs: {
        python313 = pkgs.python313Packages.fasm-toolkit;
        python314 = pkgs.python314Packages.fasm-toolkit;
      });

      devShells = forEachSystem (pkgs: {
        default = pkgs.mkShell {
          inputsFrom = [ pkgs.python3Packages.fasm-toolkit ];
          packages = [
            pkgs.ruff
            pkgs.ty
          ];
          shellHook = ''
            export PYTHONPATH="$PWD/src''${PYTHONPATH:+:$PYTHONPATH}"
          '';
        };
      });
    };
}
