# `nix build` / `nix run` build the `plexure` command line tool.
{ inputs, pkgs, ... }: import ./packages/plexure.nix { inherit inputs pkgs; }
