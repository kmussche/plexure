# The Pyodide distribution `plexure web` serves for browser nodes (see
# PLEXURE_PYODIDE): the runtime, the packages scripts may use there, and Plexure.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  pyodide = import ../pyodide.nix { inherit inputs pkgs; };
in
pkgs.runCommand "plexure-pyodide-dist-${common.version}"
  {
    nativeBuildInputs = [ pkgs.python3 ];
    passthru.pyodideVersion = pyodide.pins.version;
  }
  ''
    mkdir -p $out
    cp ${pyodide.base}/* $out/
    wheel=$(echo ${pyodide.wheel}/*.whl)
    cp $wheel $out/
    python3 - $out "$(basename $wheel)" ${common.version} <<'PY'
    import json, sys
    out, wheel, version = sys.argv[1:]
    json.dump({"version": version, "wheel": wheel}, open(f"{out}/plexure.json", "w"))
    PY
  ''
