# Clippy for the wasm-only code, which the native clippy check cannot see.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
in
common.craneLib.cargoClippy (
  common.wasmArgs
  // {
    pname = "plexure-web";
    cargoArtifacts = common.craneLib.buildDepsOnly common.wasmArgs;
    cargoClippyExtraArgs = "--all-targets -- --deny warnings";
  }
)
