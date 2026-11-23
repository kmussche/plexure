{ flake, pkgs, ... }:
let
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    flake.packages.${pkgs.stdenv.hostPlatform.system}.default
  ]);
in
pkgs.runCommand "pytest" { nativeBuildInputs = [ python ]; } ''
  cp -r ${../../tests} tests
  pytest tests
  touch $out
''
