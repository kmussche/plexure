# Tests of the scripts of the repository (`scripts/`, used by CI), which need nothing
# else: not the built library, so apart from the tests of that.
{ pkgs, ... }:
pkgs.runCommand "scripts-test"
  { nativeBuildInputs = [ (pkgs.python3.withPackages (ps: [ ps.pytest ])) ]; }
  ''
    mkdir -p repo/tests
    cp -r ${../../scripts} repo/scripts
    cp -r ${../../tests/scripts} repo/tests/scripts
    cd repo
    pytest tests/scripts -p no:cacheprovider
    touch $out
  ''
