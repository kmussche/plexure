# Browser tests: runs `plexure web` and drives the UI with Playwright.
{ flake, pkgs, ... }:
let
  inherit (pkgs.stdenv.hostPlatform) system;
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    ps.pytest-playwright
  ]);
in
pkgs.runCommand "e2e"
  {
    nativeBuildInputs = [
      python
      flake.packages.${system}.plexure
    ];
    PLAYWRIGHT_BROWSERS_PATH = pkgs.playwright-driver.browsers;
    PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
  }
  ''
    export HOME=$TMPDIR
    cp -r ${../../tests/e2e} tests
    pytest tests -p no:cacheprovider
    touch $out
  ''
