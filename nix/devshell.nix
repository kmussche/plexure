{
  inputs,
  pkgs,
  flake,
  system,
}:
let
  common = import ./common.nix { inherit inputs pkgs; };
  inherit (common) craneLib;
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    ps.pytest-playwright
    ps.polars
    ps.numpy
    ps.pillow
    ps.pydantic
    ps.matplotlib
    ps.plotnine
  ]);
  interactive-check = (
    pkgs.writeShellScriptBin "interactive-check" ''
      nix run .#checks.x86_64-linux.\$1.driverInteractive
    ''
  );
  # Builds the wasm bundle into target/web-dist (embedded by `plexure web`).
  build-web = pkgs.writeShellScriptBin "build-web" ''
    set -euo pipefail
    cargo build --release --package plexure-web --target wasm32-unknown-unknown
    rm -rf target/web-dist
    wasm-bindgen --target web --no-typescript --out-dir target/web-dist --out-name plexure_web \
      target/wasm32-unknown-unknown/release/plexure_web.wasm
    cp crates/plexure-web/index.html crates/plexure-web/pyodide_worker.js target/web-dist/
  '';
  # Writes the license notices into target/ (embedded in the UI).
  build-licenses = pkgs.writeShellScriptBin "build-licenses" ''
    exec bash scripts/third-party-licenses.sh target/third-party-licenses.txt
  '';
  # Builds the Python module into python/plexure, for the plexure worker and tests.
  build-py = pkgs.writeShellScriptBin "build-py" ''
    set -euo pipefail
    cargo build --package plexure-py --features extension-module
    cp target/debug/lib_plexure.so python/plexure/_plexure.abi3.so
  '';
  # Builds the Pyodide distribution for pyodide nodes into target/pyodide.
  build-pyodide = pkgs.writeShellScriptBin "build-pyodide" ''
    exec nix build .#plexure-pyodide -o target/pyodide
  '';
  # Builds everything and runs the browser tests against the dev build.
  e2e = pkgs.writeShellScriptBin "e2e" ''
    set -euo pipefail
    build-web
    build-py
    build-pyodide
    cargo build --package plexure-cli
    PLEXURE_PYODIDE="$PWD/target/pyodide" PYTHONPATH="$PWD/python" PLEXURE_BIN=target/debug/plexure pytest tests/e2e "$@"
  '';
in
craneLib.devShell {
  packages = with pkgs; [
    nixd
    cargo-edit
    cargo-release
    just
    interactive-check
    build-web
    build-py
    build-licenses
    build-pyodide
    cargo-about
    jq
    e2e
    rust-analyzer
    maturin
    python
    uv
    wasm-bindgen-cli
    mcp-nixos
    nixfmt
    taplo
    prettier
  ];

  env = {
    PYO3_PYTHON = "${python}/bin/python3";
    PLAYWRIGHT_BROWSERS_PATH = "${pkgs.playwright-driver.browsers}";
    PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
    # Lets `cargo run -- ui` find GL / wayland / x11 libraries.
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath common.runtimeLibs;
  };

  shellHook = ''
    if command -v jj > /dev/null; then
      jj config set --repo fix.tools.treefmt.command '["nix", "fmt", "--", "--stdin", "$path"]'
      jj config set --repo fix.tools.treefmt.patterns '["glob:**/*.rs", "glob:**/*.nix", "glob:**/*.toml", "glob:**/*.json", "glob:**/*.jsonc", "glob:**/*.yaml", "glob:**/*.yml", "glob:**/*.html"]'
    fi
  '';
}
