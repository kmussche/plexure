# Shared build definitions for the packages and checks.
{ inputs, pkgs }:
let
  craneLib = import ./cranelib.nix { inherit inputs pkgs; };
  inherit (pkgs) lib;
  python = pkgs.python3;
in
rec {
  inherit craneLib python;

  root = ./..;

  # The root Cargo.toml is a virtual workspace, so crane can't infer these.
  version = (fromTOML (builtins.readFile (root + "/Cargo.toml"))).workspace.package.version;

  # `version` as Python spells it: dev snapshots are `X.Y.Z-dev.N` to Cargo (see
  # scripts/publish.py).
  pythonPackageVersion = builtins.replaceStrings [ "-dev." ] [ ".dev" ] version;

  # The commit being built, which the web page and server compare. Only given to the
  # final builds, so that dependencies are not rebuilt for every commit.
  # $PLEXURE_COMMIT (only seen with `--impure`) is for CI, which edits the version
  # before building and thereby makes the tree dirty.
  commit =
    let
      given = builtins.getEnv "PLEXURE_COMMIT";
    in
    if given != "" then given else inputs.self.rev or inputs.self.dirtyRev or "unknown";

  # Rust sources plus the non-rust files the build needs.
  src = lib.fileset.toSource {
    inherit root;
    fileset = lib.fileset.unions [
      (craneLib.fileset.commonCargoSources root)
      (root + "/crates/plexure-web/index.html")
      (root + "/crates/plexure-web/pyodide_worker.js")
      (root + "/crates/plexure-web/src/db.js")
      (root + "/crates/plexure-web/src/memory.js")
      (root + "/LICENSE")
      (root + "/python/plexure/guide.md")
      (root + "/crates/plexure-ui/assets/pyodide-icon.svg")
      # The graphs of the examples, which the tests of the layout lay out.
      (lib.fileset.fileFilter (file: file.hasExt "json") (
        root + "/crates/plexure-ui/src/layout/fixtures"
      ))
    ];
  };

  # Arguments for building the workspace natively (CLI, python module, tests).
  commonArgs = {
    inherit src version;
    pname = "plexure-workspace";
    strictDeps = true;
    nativeBuildInputs = [ python ];
    env.PYO3_PYTHON = "${python}/bin/python3";
  };

  # Arguments for building the wasm bundle.
  wasmArgs = {
    inherit src version;
    pname = "plexure-web";
    strictDeps = true;
    CARGO_BUILD_TARGET = "wasm32-unknown-unknown";
    cargoExtraArgs = "--locked --package plexure-web";
    doCheck = false;
  };

  # Libraries eframe loads at runtime (dlopen) on Linux.
  runtimeLibs = with pkgs; [
    libGL
    libxkbcommon
    wayland
    libx11
    libxcursor
    libxi
    libxrandr
  ];

  # For what is shipped (`plexure`, the web bundle and the wheel): optimized across
  # all crates, which draws a tenth faster and is smaller. Not in cargo's release
  # profile, as it makes rebuilding many times slower.
  shipEnv = {
    CARGO_PROFILE_RELEASE_LTO = "fat";
    CARGO_PROFILE_RELEASE_CODEGEN_UNITS = "1";
  };

  # Dependencies built once and shared by clippy and test.
  nativeDeps = craneLib.buildDepsOnly commonArgs;
}
