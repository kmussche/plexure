{ inputs, pkgs }:
let
  craneLib = import ./cranelib.nix {
    inherit inputs pkgs;
  };
  python = pkgs.python3;
  pyVersion = python.pythonVersion;

  commonArgs = {
    src = craneLib.cleanCargoSource ./..;
    strictDeps = true;
    nativeBuildInputs = [ python ];
    env.PYO3_PYTHON = "${python}/bin/python3";
  };

  cdylib = craneLib.buildPackage (
    commonArgs
    // {
      cargoArtifacts = craneLib.buildDepsOnly (
        commonArgs // { cargoExtraArgs = "--features extension-module"; }
      );
      cargoExtraArgs = "--features extension-module";
      # Tests are run by the checks, where the extension-module feature is off.
      doCheck = false;
    }
  );
in
# Python module: `import plexure` works with this on PYTHONPATH.
python.pkgs.toPythonModule (
  pkgs.runCommand "plexure-${cdylib.version}" { } ''
    site=$out/${python.sitePackages}
    mkdir -p $site
    cp ${cdylib}/lib/libplexure.so $site/plexure.abi3.so
  ''
)
