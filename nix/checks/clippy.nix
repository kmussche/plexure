{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
in
common.craneLib.cargoClippy (
  common.commonArgs
  // {
    cargoArtifacts = common.nativeDeps;
    cargoClippyExtraArgs = "--workspace --all-targets -- --deny warnings";
  }
)
