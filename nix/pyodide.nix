# Pyodide for browser nodes: Plexure built for it (the wheel which browsers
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
in
{
  inherit
    pins
    emscripten
    pythonVersion
    platformVersion
    ;
  # The runtime and the packages scripts may use there, without Plexure. Assembled
  # as `plexure pyodide fetch` does, which checks the hashes of `pyodide.json`.
  base = pkgs.runCommand "pyodide-base-${pins.version}" { nativeBuildInputs = [ pkgs.python3 ]; } ''
    mkdir core files
    tar -xjf ${core} -C core
    cp core/pyodide/{${lib.concatMapStringsSep "," (f: f.file) pins.runtime}} files/
    ${lib.concatMapStringsSep "\n" (p: "cp ${p} files/${p.file}") packages}
    python3 ${../python/plexure/_pyodide.py} assemble ${./pyodide.json} files $out
  '';

  inherit wheel;

  # What the Plexure wheel has for browser nodes: Plexure for Pyodide, and the pins
  # by which `plexure pyodide fetch` gets Pyodide itself.
  bundled = pkgs.runCommand "plexure-pyodide-bundled-${common.version}" { } ''
    mkdir -p $out
    cp ${wheel}/*.whl $out/
    cp ${./pyodide.json} $out/pyodide.json
    printf '{"version": "%s", "wheel": "%s"}\n' ${common.version} \
      "$(basename ${wheel}/*.whl)" > $out/plexure.json
  '';
}
