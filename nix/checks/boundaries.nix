# The core knows no plugin (docs/plugins.md): nothing of `plexure-core`,
# `plexure-ui` or the generic Python modules names one.
{ pkgs, ... }:
pkgs.runCommand "boundaries" { nativeBuildInputs = [ pkgs.python3 ]; } ''
  mkdir -p crates scripts python
  cp -r ${../../crates/plexure-core} crates/plexure-core
  cp -r ${../../crates/plexure-ui} crates/plexure-ui
  mkdir crates/plexure-py
  cp ${../../crates/plexure-py/Cargo.toml} crates/plexure-py/Cargo.toml
  cp -r ${../../python/plexure} python/plexure
  cp ${../../scripts/check-boundaries.py} scripts/check-boundaries.py
  python3 scripts/check-boundaries.py
  touch $out
''
