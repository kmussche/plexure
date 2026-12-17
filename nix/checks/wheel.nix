# Installs the built wheel offline (as a user of the package index would, without any
# compilation) and runs the Python tests against it.
{ flake, pkgs, ... }:
let
  inherit (pkgs.stdenv.hostPlatform) system;
  wheels = flake.packages.${system}.plexure-wheel;
  python = pkgs.python3.withPackages (ps: [
    ps.pytest
    ps.pip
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
  ]);
in
pkgs.runCommand "wheel-check"
  {
    nativeBuildInputs = [
      python
      pkgs.auditwheel
      pkgs.patchelf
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
    # For browser nodes: what gets Pyodide, but not Pyodide.
    test -f $TMPDIR/site/plexure/pyodide_dist/pyodide.json
    test -f $TMPDIR/site/plexure/pyodide_dist/plexure.json
    test -f $TMPDIR/site/plexure/pyodide_dist/*.whl
    test ! -e $TMPDIR/site/plexure/pyodide_dist/pyodide.asm.wasm
    grep -q egui_dock $TMPDIR/site/plexure/THIRD_PARTY_LICENSES.txt
    grep -q 'The Hack font' $TMPDIR/site/plexure/THIRD_PARTY_LICENSES.txt
    grep -q 'The Pyodide logo' $TMPDIR/site/plexure/THIRD_PARTY_LICENSES.txt
    test -f $TMPDIR/site/plexure-*.dist-info/licenses/LICENSE
    tar -tzf ${wheels}/*.tar.gz | grep -x '[^/]*/LICENSE'
    cp -r ${../../tests/lib} tests
    export PYTHONPATH=$TMPDIR/site
    # A real manylinux system has /lib64/ld-linux-x86-64.so.2; the nix sandbox
    # does not, so point the installed copy at the nix loader (test only).
    patchelf --set-interpreter ${pkgs.stdenv.cc.libc}/lib/ld-linux-x86-64.so.2 \
      $TMPDIR/site/plexure/bin/plexure
    # The bundled executable runs through the installed console script.
    $TMPDIR/site/bin/plexure --version
    $TMPDIR/site/bin/plexure web --help > /dev/null
    $TMPDIR/site/bin/plexure docs | cmp - $TMPDIR/site/plexure/guide.md
    pytest tests -p no:cacheprovider
    touch $out
  ''
