{ inputs, pkgs }:
(inputs.crane.mkLib pkgs).overrideToolchain (
  p:
  p.rust-bin.stable."1.92.0".default.override {
    extensions = [ "rust-src" ];
  }
)
