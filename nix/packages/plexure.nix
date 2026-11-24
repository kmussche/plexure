# The `plexure` command line tool (with the web bundle embedded).
{
  inputs,
  pkgs,
  ...
}:
let
  common = import ../common.nix { inherit inputs pkgs; };
in
common.craneLib.buildPackage (
  common.commonArgs
  // {
    pname = "plexure";
    cargoArtifacts = common.nativeDeps;
    cargoExtraArgs = "--locked --package plexure-cli";
    # Tests run as separate flake checks.
    doCheck = false;
    nativeBuildInputs = common.commonArgs.nativeBuildInputs ++ [ pkgs.makeWrapper ];
    env = common.commonArgs.env // {
      PLEXURE_WEB_DIST = import ./plexure-web.nix { inherit inputs pkgs; };
    };
    postInstall = ''
      wrapProgram $out/bin/plexure \
        --prefix LD_LIBRARY_PATH : ${pkgs.lib.makeLibraryPath common.runtimeLibs}
    '';
    meta.mainProgram = "plexure";
  }
)
