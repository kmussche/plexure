# Distributable Python artifacts (published to Forgejo Packages): a manylinux abi3 wheel (bundling the
# `plexure` CLI/UI executable; no compiler
# needed on install) and an sdist. zig is used as the linker so the wheel only
# requires an old glibc, instead of the very recent one in nixpkgs.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  inherit (common) craneLib;
  inherit (pkgs) lib;

  src = lib.fileset.toSource {
    root = common.root;
    fileset = lib.fileset.unions [
      (craneLib.fileset.commonCargoSources common.root)
      (common.root + "/pyproject.toml")
      (common.root + "/crates/plexure-ui/assets/pyodide-icon.svg")
      (common.root + "/crates/plexure-web/src/db.js")
      (common.root + "/crates/plexure-web/src/memory.js")
      (common.root + "/LICENSE")
      (common.root + "/README.md")
      (common.root + "/python")
    ];
  };
  vendorDir = craneLib.vendorCargoDeps { inherit src; };
  webDist = import ./plexure-web.nix { inherit inputs pkgs; };
  licenses = import ./plexure-licenses.nix { inherit inputs pkgs; };
  pyodide = import ../pyodide.nix { inherit inputs pkgs; };
in
pkgs.stdenv.mkDerivation {
  pname = "plexure-wheel";
  version = (lib.importTOML ../../Cargo.toml).workspace.package.version;
  dontFixup = true;
  inherit src;
  env = common.shipEnv;

  nativeBuildInputs = [
    craneLib.cargo
    craneLib.rustc
    pkgs.maturin
    pkgs.cargo-zigbuild
    pkgs.zig
    common.python
  ];

  buildPhase = ''
    runHook preBuild
    export HOME=$TMPDIR
    # nix sets this, which would override the manylinux platform tag.
    unset _PYTHON_HOST_PLATFORM
    export ZIG_GLOBAL_CACHE_DIR=$TMPDIR/zig-global ZIG_LOCAL_CACHE_DIR=$TMPDIR/zig-local
    mkdir -p .cargo
    cat ${vendorDir}/config.toml >> .cargo/config.toml
    # sdist first: it must not contain the prebuilt executable.
    maturin sdist --out dist

    # The CLI (with the web bundle embedded), bundled into the wheel.
    export PLEXURE_WEB_DIST=${webDist}
    export PLEXURE_COMMIT=${common.commit}
    export PLEXURE_LICENSES=${licenses}
    cargo zigbuild --release --locked --offline \
      --package plexure-cli --target x86_64-unknown-linux-gnu.2.28
    mkdir -p python/plexure/bin
    cp target/x86_64-unknown-linux-gnu/release/plexure python/plexure/bin/
    # The notices of what the executable and the module include.
    cp ${licenses} python/plexure/THIRD_PARTY_LICENSES.txt

    # For nodes run in the browser.
    cp -r ${pyodide.bundled} python/plexure/pyodide_dist
    chmod -R u+w python/plexure/pyodide_dist
    maturin build --release --locked --offline --zig \
      --target x86_64-unknown-linux-gnu \
      --compatibility manylinux_2_28 \
      --interpreter python3 --out dist
    runHook postBuild
  '';

  installPhase = ''
    mkdir -p $out
    cp dist/* $out/
  '';
}
