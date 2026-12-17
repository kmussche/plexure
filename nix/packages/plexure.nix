# The `plexure` command line tool (with the web bundle embedded).
{
  inputs,
  pkgs,
  ...
}:
let
  common = import ../common.nix { inherit inputs pkgs; };
  args = common.commonArgs // {
    env = common.commonArgs.env // common.shipEnv;
  };
  licenses = import ./plexure-licenses.nix { inherit inputs pkgs; };
  # For nodes run in the browser by `plexure web`.
  pyodide = import ./plexure-pyodide.nix { inherit inputs pkgs; };
  # For scripts with GStreamer pipelines.
  gstreamer = import ../ext/gstreamer.nix { inherit pkgs; };
  # Interpreter used to run scripts given to `plexure ui|web` (see PLEXURE_PYTHON).
  # Polars, numpy, Pillow, tifffile, pydantic, matplotlib, plotnine and Dear ImGui Bundle, for
  # scripts with data frames, images, models, plots and ImGui views (optional for Plexure itself).
  python = common.python.withPackages (
    ps:
    [
      (import ./plexure-py.nix { inherit inputs pkgs; })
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
    ]
    ++ gstreamer.pythonPackages ps
  );
in
common.craneLib.buildPackage (
  args
  // {
    pname = "plexure";
    cargoArtifacts = common.craneLib.buildDepsOnly args;
    cargoExtraArgs = "--locked --package plexure-cli";
    # Tests run as separate flake checks.
    doCheck = false;
    nativeBuildInputs = args.nativeBuildInputs ++ [ pkgs.makeWrapper ];
    env = args.env // {
      PLEXURE_COMMIT = common.commit;
      PLEXURE_LICENSES = licenses;
      PLEXURE_WEB_DIST = import ./plexure-web.nix { inherit inputs pkgs; };
    };
    postInstall = ''
      install -Dm644 ${../../LICENSE} $out/share/doc/plexure/LICENSE
      install -Dm644 ${licenses} $out/share/doc/plexure/THIRD_PARTY_LICENSES.txt
      wrapProgram $out/bin/plexure \
        --set-default PLEXURE_PYTHON ${python}/bin/python3 \
        --set-default PLEXURE_PYODIDE ${pyodide} \
        --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath common.runtimeLibs} \
        --suffix GI_TYPELIB_PATH : ${gstreamer.env.GI_TYPELIB_PATH} \
        --suffix GST_PLUGIN_SYSTEM_PATH_1_0 : ${gstreamer.env.GST_PLUGIN_SYSTEM_PATH_1_0}
    '';
    meta.mainProgram = "plexure";
  }
)
