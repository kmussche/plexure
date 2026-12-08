# Rust unit tests, including the egui_kittest UI tests and CLI tests.
{
  inputs,
  pkgs,
  ...
}:
let
  common = import ../common.nix { inherit inputs pkgs; };
in
common.craneLib.cargoTest (
  common.commonArgs
  // {
    cargoArtifacts = common.nativeDeps;
    cargoTestExtraArgs = "--workspace";
    env = common.commonArgs.env // {
      PLEXURE_WEB_DIST = import ../packages/plexure-web.nix { inherit inputs pkgs; };
      # The session tests run real Python workers, some of them with the libraries
      # whose values `persist` nodes keep, and those of the images and plots exports
      # write.
      PLEXURE_PYTHON = "${
        common.python.withPackages (ps: [
          ps.matplotlib
          ps.numpy
          ps.pillow
          ps.polars
          ps.tifffile
        ])
      }/bin/python3";
      PYTHONPATH = "${
        import ../packages/plexure-py.nix { inherit inputs pkgs; }
      }/${common.python.sitePackages}";
    };
  }
)
