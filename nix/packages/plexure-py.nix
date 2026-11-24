# The Python module: `import plexure` works with this on PYTHONPATH.
{ inputs, pkgs, ... }:
let
  common = import ../common.nix { inherit inputs pkgs; };
  inherit (common) python;
  args = common.commonArgs // {
    cargoExtraArgs = "--locked --package plexure-py --features extension-module";
  };
  cdylib = common.craneLib.buildPackage (
    args
    // {
      pname = "plexure-py";
      cargoArtifacts = common.craneLib.buildDepsOnly args;
      # Tests run as separate flake checks, without the extension-module feature.
      doCheck = false;
    }
  );
in
python.pkgs.toPythonModule (
  pkgs.runCommand "plexure-py-${cdylib.version}" { } ''
    site=$out/${python.sitePackages}
    mkdir -p $site
    cp -r ${../../python/plexure} $site/plexure
    chmod -R u+w $site
    cp ${cdylib}/lib/lib_plexure.so $site/plexure/_plexure.abi3.so
  ''
)
