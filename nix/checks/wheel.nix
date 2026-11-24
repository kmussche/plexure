# Installs the built wheel offline (as a user of PyPI would, without any
# compilation) and runs the Python tests against it.
{ flake, pkgs, ... }:
let
  inherit (pkgs.stdenv.hostPlatform) system;
  wheels = flake.packages.${system}.plexure-wheel;
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    ps.pip
  ]);
in
pkgs.runCommand "wheel-check"
  {
    nativeBuildInputs = [
      python
      pkgs.auditwheel
    ];
  }
  ''
    export HOME=$TMPDIR
    wheel=$(echo ${wheels}/*.whl)
    echo "wheel: $wheel"
    case "$wheel" in
      *-cp311-abi3-manylinux*x86_64.whl) ;;
      *) echo "unexpected wheel tag"; exit 1 ;;
    esac
    auditwheel show "$wheel"
    pip install --no-index --no-deps --no-build-isolation --target $TMPDIR/site "$wheel"
    test -f $TMPDIR/site/plexure/py.typed
    cp -r ${../../tests/lib} tests
    PYTHONPATH=$TMPDIR/site pytest tests -p no:cacheprovider
    touch $out
  ''
