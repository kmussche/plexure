# The Python code is free of ruff warnings, as an editor would show them, and formatted.
{ pkgs, ... }:
pkgs.runCommand "ruff" { nativeBuildInputs = [ pkgs.ruff ]; } ''
  # The configuration, and the directories with Python code. `src` of the former
  # makes `plexure` a first-party import.
  cp ${../../pyproject.toml} pyproject.toml
  cp -r ${../../examples} examples
  cp -r ${../../pyodide} pyodide
  cp -r ${../../python} python
  cp -r ${../../scripts} scripts
  cp -r ${../../tests} tests
  ruff check --no-cache .
  ruff format --no-cache --diff .
  touch $out
''
