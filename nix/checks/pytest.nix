# Python tests of the Plexure library.
{ flake, pkgs, ... }:
let
  gstreamer = import ../ext/gstreamer.nix { inherit pkgs; };
  python = pkgs.python3.withPackages (
    ps:
    [
      ps.pytest
      ps.polars
      ps.narwhals
      ps.pandas
      ps.pyarrow
      ps.numpy
      ps.pillow
      ps.tifffile
      ps.pydantic
      ps.matplotlib
      ps.plotnine
      (pkgs.callPackage ../ext/imgui-bundle.nix { })
      flake.packages.${pkgs.stdenv.hostPlatform.system}.plexure-py
    ]
    ++ gstreamer.pythonPackages ps
  );
in
pkgs.runCommand "pytest"
  ({ nativeBuildInputs = [ python ] ++ gstreamer.libraries; } // gstreamer.env)
  ''
    # Matplotlib logs a warning without one, which the worker passes on.
    export HOME=$TMPDIR
    # OpenGL without a window or GPU, for what ImGui views read textures back from;
    # its test is to fail rather than be skipped without.
    export LD_LIBRARY_PATH=${pkgs.libglvnd}/lib
    export __EGL_VENDOR_LIBRARY_DIRS=${pkgs.mesa}/share/glvnd/egl_vendor.d
    export PLEXURE_REQUIRE_OPENGL=1
    cp -r ${../../tests/lib} tests
    # imgui_first: see the plugin.
    PYTHONPATH=$PWD/tests:$PYTHONPATH pytest -p imgui_first tests
    touch $out
  ''
