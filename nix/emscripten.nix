# The Emscripten SDK of the version Pyodide is built with, which extension modules
# for it have to be built with too (see `PYODIDE_EMSCRIPTEN_VERSION` of its
# cross build environment). nixpkgs has other versions. The official binaries.
{ pkgs }:
pkgs.stdenv.mkDerivation {
  pname = "emscripten-for-pyodide";
  version = "5.0.3";
  src = pkgs.fetchurl {
    url = "https://storage.googleapis.com/webassembly/emscripten-releases-builds/linux/065bfade0ee2c02138b83cb10049d8be95e146b6/wasm-binaries.tar.xz";
    sha256 = "0rai4pivy6j3b3kmigksmj6kxmiyibxnkw6cbi9xq7li4kdrdsbs";
  };
  nativeBuildInputs = [ pkgs.autoPatchelfHook ];
  buildInputs = with pkgs; [
    stdenv.cc.cc.lib
    zlib
    libxml2
    ncurses
  ];
  # Bundled tools that are not needed bring dependencies of their own.
  autoPatchelfIgnoreMissingDeps = true;
  dontStrip = true;
  installPhase = ''
    runHook preInstall
    mkdir -p $out
    cp -r . $out/
    cat > $out/em-config <<EOF
    LLVM_ROOT = '$out/bin'
    BINARYEN_ROOT = '$out'
    EMSCRIPTEN_ROOT = '$out/emscripten'
    NODE_JS = '${pkgs.nodejs}/bin/node'
    EOF
    runHook postInstall
  '';
}
