# The Pyodide distribution `plexure web` serves for pyodide nodes (see
# PLEXURE_PYODIDE): the runtime, the packages scripts may use there, and plexure.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  pyodide = import ../pyodide.nix { inherit inputs pkgs; };
  inherit (pyodide) pins;

  core = pkgs.fetchurl { inherit (pins.core) url sha256; };
  packages = map (
    package:
    pkgs.fetchurl {
      url = "https://cdn.jsdelivr.net/pyodide/v${pins.version}/full/${package.file}";
      inherit (package) sha256;
    }
    // {
      inherit (package) file;
    }
  ) pins.packages;
in
pkgs.runCommand "plexure-pyodide-dist-${common.version}"
  {
    nativeBuildInputs = [ pkgs.python3 ];
    passthru.pyodideVersion = pins.version;
  }
  ''
    mkdir -p $out core
    tar -xjf ${core} -C core
    for file in pyodide.mjs pyodide.asm.mjs pyodide.asm.wasm python_stdlib.zip; do
      cp core/pyodide/$file $out/
    done
    ${pkgs.lib.concatMapStringsSep "\n" (p: "cp ${p} $out/${p.file}") packages}
    wheel=$(echo ${pyodide.wheel}/*.whl)
    cp $wheel $out/
    python3 - core/pyodide/pyodide-lock.json $out ${../pyodide.json} \
      "$(basename $wheel)" ${common.version} <<'PY'
    import json, sys
    lock_path, out, pins, wheel, version = sys.argv[1:]
    lock = json.load(open(lock_path))
    # Only what is here, so that Pyodide does not look for more.
    names = {package["name"] for package in json.load(open(pins))["packages"]}
    lock["packages"] = {k: v for k, v in lock["packages"].items() if k in names}
    assert len(lock["packages"]) == len(names)
    json.dump(lock, open(f"{out}/pyodide-lock.json", "w"))
    json.dump({"version": version, "wheel": wheel}, open(f"{out}/plexure.json", "w"))
    PY
  ''
