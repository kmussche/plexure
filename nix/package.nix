{ inputs, pkgs }:
let
  craneLib = import ./cranelib.nix {
    inherit inputs pkgs;
  };
in
let
  commonArgs = {
    src = craneLib.cleanCargoSource ./..;
    strictDeps = true;
    buildInputs = [ ];
  };
  crate = craneLib.buildPackage (
    commonArgs
    // {
      cargoArtifacts = craneLib.buildDepsOnly commonArgs;
    }
  );
in
crate
