# The examples have no type errors or warnings, as an editor would show them.
{ pkgs, ... }:
let
  # What the examples import, besides plexure.
  python = pkgs.python3.withPackages (ps: [
    ps.polars
    ps.numpy
    ps.pillow
    ps.tifffile
    ps.pydantic
    ps.matplotlib
    ps.plotnine
  ]);
in
pkgs.runCommand "basedpyright" { nativeBuildInputs = [ pkgs.basedpyright ]; } ''
  export HOME=$TMPDIR
  # The configuration, and plexure's sources and stubs (the module is not needed).
  cp ${../../pyproject.toml} pyproject.toml
  cp -r ${../../python} python
  cp -r ${../../examples} examples
  basedpyright --warnings --pythonpath ${python}/bin/python3 examples
  touch $out
''
