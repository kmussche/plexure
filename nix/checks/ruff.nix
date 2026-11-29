# The examples are free of ruff warnings, as an editor would show them, and formatted.
{ pkgs, ... }:
pkgs.runCommand "ruff" { nativeBuildInputs = [ pkgs.ruff ]; } ''
  # The configuration, and the package which makes `plexure` a first-party import.
  cp ${../../pyproject.toml} pyproject.toml
  mkdir python
  cp -r ${../../python/plexure} python/plexure
  cp -r ${../../examples} examples
  ruff check --no-cache examples
  ruff format --no-cache --diff examples
  touch $out
''
