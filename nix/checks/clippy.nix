{ inputs, pkgs, ... }:
let
  craneLib = import ../cranelib.nix { inherit inputs pkgs; };
  python = pkgs.python3;
  commonArgs = {
    src = craneLib.cleanCargoSource ../..;
    strictDeps = true;
    nativeBuildInputs = [ python ];
    env.PYO3_PYTHON = "${python}/bin/python3";
  };
in
craneLib.cargoClippy (
  commonArgs
  // {
    cargoArtifacts = craneLib.buildDepsOnly commonArgs;
    cargoClippyExtraArgs = "--all-targets -- --deny warnings";
  }
)
