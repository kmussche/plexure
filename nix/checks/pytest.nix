# Python tests of the plexure library.
{ flake, pkgs, ... }:
let
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    ps.polars
    ps.numpy
    ps.pillow
    ps.tifffile
    ps.pydantic
    ps.matplotlib
    ps.plotnine
    flake.packages.${pkgs.stdenv.hostPlatform.system}.plexure-py
  ]);
in
pkgs.runCommand "pytest" { nativeBuildInputs = [ python ]; } ''
  # Matplotlib logs a warning without one, which the worker passes on.
  export HOME=$TMPDIR
  cp -r ${../../tests/lib} tests
  pytest tests
  touch $out
''
