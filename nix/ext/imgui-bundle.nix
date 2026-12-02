# Dear ImGui Bundle, for `plexure.ext.imgui.ImGui`: nixpkgs does not have it, so this is its
# wheel from PyPI. The wheel is for one Python version: when that of nixpkgs
# changes, change the tags and the hash.
{
  lib,
  stdenv,
  python3Packages,
  fetchPypi,
  autoPatchelfHook,
  libGL,
  libx11,
  zlib,
}:
python3Packages.buildPythonPackage rec {
  pname = "imgui-bundle";
  version = "1.93.101";
  format = "wheel";

  src = fetchPypi {
    pname = "imgui_bundle";
    inherit version format;
    dist = "cp314";
    python = "cp314";
    abi = "cp314";
    platform = "manylinux_2_28_x86_64";
    hash = "sha256-qxZpm/PmgI/MJasM8Vr6NyfWU9u8Knx+WLJbmq7YcWw=";
  };

  nativeBuildInputs = [ autoPatchelfHook ];
  buildInputs = [
    stdenv.cc.cc.lib
    libGL
    libx11
    zlib
  ];
  dependencies = [ python3Packages.numpy ];
  pythonImportsCheck = [ "imgui_bundle" ];

  meta = {
    description = "Dear ImGui and related libraries for Python";
    homepage = "https://github.com/pthom/imgui_bundle";
    license = lib.licenses.mit;
    sourceProvenance = [ lib.sourceTypes.binaryNativeCode ];
    platforms = [ "x86_64-linux" ];
  };
}
