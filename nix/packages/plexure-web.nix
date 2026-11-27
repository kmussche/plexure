# The wasm bundle (index.html + js glue + wasm) that runs in a browser.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  wasm-bindgen-cli = pkgs.wasm-bindgen-cli;
  args = common.wasmArgs // {
    env = common.shipEnv;
  };
in
common.craneLib.buildPackage (
  args
  // {
    pname = "plexure-web";
    cargoArtifacts = common.craneLib.buildDepsOnly args;
    nativeBuildInputs = [
      wasm-bindgen-cli
      pkgs.binaryen
    ];
    env = args.env // {
      PLEXURE_COMMIT = common.commit;
      PLEXURE_LICENSES = import ./plexure-licenses.nix { inherit inputs pkgs; };
    };
    installPhaseCommand = ''
      mkdir -p $out
      wasm-bindgen --target web --no-typescript \
        --out-dir $out --out-name plexure_web \
        target/wasm32-unknown-unknown/release/plexure_web.wasm
      # Makes the download notably smaller.
      wasm-opt -O3 $out/plexure_web_bg.wasm -o $out/plexure_web_bg.wasm
      cp crates/plexure-web/index.html crates/plexure-web/pyodide_worker.js $out/
    '';
  }
)
