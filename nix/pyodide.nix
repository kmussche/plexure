# Pyodide for pyodide nodes: plexure built for it (the wheel which browsers
# install to compute them) and the rest of the distribution (`base`). The version
# of Pyodide is in `pyodide.json`.
{ inputs, pkgs }:
let
  common = import ./common.nix { inherit inputs pkgs; };
  inherit (common) craneLib;
  inherit (pkgs) lib;
  emscripten = import ./emscripten.nix { inherit pkgs; };
  pins = lib.importJSON ./pyodide.json;
  # Of the Python of that Pyodide.
  pythonVersion = "3.14";
  platformVersion = "2026_0";
  src = lib.fileset.toSource {
    root = common.root;
    fileset = lib.fileset.unions [
      (craneLib.fileset.commonCargoSources common.root)
      (common.root + "/pyproject.toml")
      (common.root + "/LICENSE")
      (common.root + "/README.md")
      (common.root + "/python")
    ];
  };
  vendorDir = craneLib.vendorCargoDeps { inherit src; };
  licenses = import ./packages/plexure-licenses.nix { inherit inputs pkgs; };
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
{
  inherit
    pins
    emscripten
    pythonVersion
    platformVersion
    ;
  # The runtime and the packages scripts may use there, without plexure.
  base = pkgs.runCommand "pyodide-base-${pins.version}" { nativeBuildInputs = [ pkgs.python3 ]; } ''
    mkdir -p $out core
    tar -xjf ${core} -C core
    for file in pyodide.mjs pyodide.asm.mjs pyodide.asm.wasm python_stdlib.zip; do
      cp core/pyodide/$file $out/
    done
    ${lib.concatMapStringsSep "\n" (p: "cp ${p} $out/${p.file}") packages}
    python3 - core/pyodide/pyodide-lock.json $out ${./pyodide.json} <<'PY'
    import json, sys
    lock_path, out, pins = sys.argv[1:]
    lock = json.load(open(lock_path))
    # Only what is here, so that Pyodide does not look for more.
    names = {package["name"] for package in json.load(open(pins))["packages"]}
    lock["packages"] = {k: v for k, v in lock["packages"].items() if k in names}
    assert len(lock["packages"]) == len(names)
    json.dump(lock, open(f"{out}/pyodide-lock.json", "w"))
    PY
  '';

  wheel = pkgs.stdenv.mkDerivation {
    pname = "plexure-emscripten-wheel";
    inherit (common) version;
    inherit src;
    dontFixup = true;

    nativeBuildInputs = [
      craneLib.cargo
      craneLib.rustc
      pkgs.maturin
      common.python
    ];

    buildPhase = ''
      runHook preBuild
      export HOME=$TMPDIR
      # nix sets this, which would override the platform tag.
      unset _PYTHON_HOST_PLATFORM
      mkdir -p .cargo
      cat ${vendorDir}/config.toml >> .cargo/config.toml
      cp -r ${emscripten}/emscripten/cache $TMPDIR/em-cache
      chmod -R u+w $TMPDIR/em-cache
      export EM_CONFIG=${emscripten}/em-config EM_CACHE=$TMPDIR/em-cache
      export PATH=${emscripten}/emscripten:$PATH
      export PYO3_CROSS_PYTHON_VERSION=${pythonVersion}
      export MATURIN_PYEMSCRIPTEN_PLATFORM_VERSION=${platformVersion}
      cp ${licenses} python/plexure/THIRD_PARTY_LICENSES.txt
      maturin build --release --locked --offline \
        --target wasm32-unknown-emscripten \
        --interpreter python${pythonVersion} --out dist
      runHook postBuild
    '';

    installPhase = ''
      mkdir -p $out
      cp dist/*.whl $out/
    '';
  };
}
