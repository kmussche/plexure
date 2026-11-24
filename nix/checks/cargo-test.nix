# Rust unit tests, including the egui_kittest UI tests and CLI tests.
{
  inputs,
  pkgs,
  ...
}:
let
  common = import ../common.nix { inherit inputs pkgs; };
in
common.craneLib.cargoTest (
  common.commonArgs
  // {
    cargoArtifacts = common.nativeDeps;
    cargoTestExtraArgs = "--workspace";
    env = common.commonArgs.env // {
      PLEXURE_WEB_DIST = import ../packages/plexure-web.nix { inherit inputs pkgs; };
    };
  }
)
