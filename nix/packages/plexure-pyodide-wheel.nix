# The `plexure-pyodide` wheel: the Pyodide distribution as a Python package, which
# `plexure[pyodide]` installs. Separate, to keep the plexure wheel small.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  version = common.pythonPackageVersion;
  dist = import ./plexure-pyodide.nix { inherit inputs pkgs; };
  python = pkgs.python3.withPackages (ps: [ ps.wheel ]);
  pyproject = pkgs.lib.importTOML ../../pyproject.toml;
  pin = "plexure-pyodide==${version}";
in
assert pkgs.lib.assertMsg (
  pyproject.project.optional-dependencies.pyodide == [ pin ]
) "the `pyodide` extra in pyproject.toml has to be `${pin}`";
pkgs.runCommand "plexure-pyodide-wheel-${version}" { nativeBuildInputs = [ python ]; } ''
  root=plexure_pyodide-${version}
  info=$root/plexure_pyodide-${version}.dist-info
  mkdir -p $root/plexure_pyodide $info/licenses $out
  cp ${../../pyodide/__init__.py} $root/plexure_pyodide/__init__.py
  cp -r ${dist} $root/plexure_pyodide/dist
  chmod -R u+w $root
  cp ${../../LICENSE} $info/licenses/LICENSE
  cat > $info/METADATA <<EOF
  Metadata-Version: 2.4
  Name: plexure-pyodide
  Version: ${version}
  Summary: The Pyodide distribution for running plexure nodes in the browser
  License-Expression: MIT AND MPL-2.0 AND PSF-2.0
  License-File: LICENSE
  Requires-Python: >=3.11
  Description-Content-Type: text/markdown

  EOF
  cat ${../../pyodide/README.md} >> $info/METADATA
  cat > $info/WHEEL <<EOF
  Wheel-Version: 1.0
  Generator: nix
  Root-Is-Purelib: true
  Tag: py3-none-any
  EOF
  wheel pack $root --dest-dir $out
''
