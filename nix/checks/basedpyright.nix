# The Python code, and that of the user guide, has no type errors or warnings, as
# an editor would show them.
{ pkgs, ... }:
let
  # What the code imports, besides Plexure.
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    ps.pytest-playwright
    ps.polars
    ps.numpy
    ps.pandas
    ps.narwhals
    ps.pyarrow
    ps.pillow
    ps.tifffile
    ps.pydantic
    ps.matplotlib
    ps.plotnine
    (pkgs.callPackage ../ext/imgui-bundle.nix { })
    ps.pygobject3
  ]);
in
pkgs.runCommand "basedpyright"
  {
    nativeBuildInputs = [
      pkgs.basedpyright
      python
    ];
  }
  ''
    export HOME=$TMPDIR
    # The configuration, and the directories with Python code. The compiled module
    # of Plexure is not needed: it has stubs.
    cp ${../../pyproject.toml} pyproject.toml
    cp -r ${../../examples} examples
        cp -r ${../../python} python
    cp -r ${../../scripts} scripts
    cp -r ${../../tests} tests
    chmod u+w .
    python3 scripts/guide-code.py guide
    basedpyright --warnings --pythonpath ${python}/bin/python3 \
      examples python scripts tests guide
    touch $out
  ''
