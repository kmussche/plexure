{ inputs, pkgs }:
(inputs.crane.mkLib pkgs).overrideToolchain (
  p:
  p.rust-bin.stable."1.100.0".default.override {
    extensions = [ "rust-src" ];
    targets = [
      "wasm32-unknown-unknown"
      "wasm32-unknown-emscripten"
    ];
  }
)
