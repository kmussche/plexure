# plexure built for Pyodide: the wheel which browsers install to compute pyodide
# nodes. The version of Pyodide is in `pyodide.json`.
{ inputs, pkgs }:
let
  common = import ./common.nix { inherit inputs pkgs; };
  inherit (common) craneLib;
  inherit (pkgs) lib;
  emscripten = import ./emscripten.nix { inherit pkgs; };
  pins = lib.importJSON ./pyodide.json;
  # Of the Python of that Pyodide.
  pythonVersion = "3.14";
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
in
{
  inherit pins;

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
      export MATURIN_PYEMSCRIPTEN_PLATFORM_VERSION=2026_0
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
