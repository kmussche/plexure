# Clippy without the default features (such as `imgui`), which the other checks
# do not compile.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
in
common.craneLib.cargoClippy (
  common.commonArgs
  // {
    cargoArtifacts = common.nativeDeps;
    cargoClippyExtraArgs = "--workspace --all-targets --no-default-features -- --deny warnings";
  }
)
