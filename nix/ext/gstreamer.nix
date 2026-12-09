# GStreamer and its Python bindings, for nodes returning pipelines. It
# comes from nixpkgs, not from PyPI: the bindings need the libraries and plugins
# they were built with. It is the version of the nixpkgs of the flake: nixpkgs never
# had 1.28.1 (it went from 1.26.11 to 1.28.4), so versions of PyGObject which differ
# are covered by tests with fakes, not by pinning.
{ pkgs }:
let
  gst = pkgs.gst_all_1;
  libraries = [
    gst.gstreamer
    gst.gst-plugins-base
    gst.gst-plugins-good
    gst.gst-plugins-bad
  ];
in
{
  # For `python3.withPackages`, besides `libraries`.
  pythonPackages = ps: [
    ps.pygobject3
    ps.gst-python
  ];

  # Where GObject introspection finds the libraries, and GStreamer its plugins
  # (and the Python bindings their overrides).
  env = {
    GI_TYPELIB_PATH = pkgs.lib.makeSearchPathOutput "out" "lib/girepository-1.0" (
      libraries ++ [ pkgs.glib ]
    );
    GST_PLUGIN_SYSTEM_PATH_1_0 = pkgs.lib.makeSearchPathOutput "lib" "lib/gstreamer-1.0" libraries;
  };

  inherit libraries;
}
