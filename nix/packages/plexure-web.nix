# The wasm bundle (index.html + js glue + wasm) that runs in a browser.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  wasm-bindgen-cli = pkgs.wasm-bindgen-cli;
in
common.craneLib.buildPackage (
  common.wasmArgs
  // {
    pname = "plexure-web";
    cargoArtifacts = common.craneLib.buildDepsOnly common.wasmArgs;
    nativeBuildInputs = [ wasm-bindgen-cli ];
    env = {
      PLEXURE_COMMIT = common.commit;
      PLEXURE_LICENSES = import ./plexure-licenses.nix { inherit inputs pkgs; };
    };
    installPhaseCommand = ''
      mkdir -p $out
      wasm-bindgen --target web --no-typescript \
        --out-dir $out --out-name plexure_web \
        target/wasm32-unknown-unknown/release/plexure_web.wasm
      cp crates/plexure-web/index.html crates/plexure-web/pyodide_worker.js $out/
    '';
  }
)
