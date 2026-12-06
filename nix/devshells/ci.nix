# What CI needs apart from nix itself: `just pdf`, and `scripts/publish.py` (version,
# upload). The default shell builds on this one, so that CI runs the same tools as
# the developer, from the same flake.lock.
{ pkgs, ... }:
pkgs.mkShell {
  packages = with pkgs; [
    git
    just
    python3
    twine
    typst
  ];
}
