{
  inputs,
  pkgs,
  flake,
  system,
}:
let
  common = import ./common.nix { inherit inputs pkgs; };
  inherit (common) craneLib;
  pyodide = import ./pyodide.nix { inherit inputs pkgs; };
  gstreamer = import ./ext/gstreamer.nix { inherit pkgs; };
  python = pkgs.python3.withPackages (
    ps:
    [
      ps.pytest
      ps.pytest-playwright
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
      (pkgs.callPackage ./ext/imgui-bundle.nix { })
    ]
    ++ gstreamer.pythonPackages ps
  );
  # A test of `fastmcp` fails in nixpkgs of 2026-12-24, and it is not in the binary
  # cache for that; to be removed when `pkgs.mcp-nixos` builds again.
  mcp-nixos = pkgs.mcp-nixos.override {
    python3Packages = pkgs.python3Packages.overrideScope (
      _: prev: {
        fastmcp = prev.fastmcp.overridePythonAttrs (old: {
          disabledTests = (old.disabledTests or [ ]) ++ [ "test_storage_data_structure" ];
        });
      }
    );
  };
  interactive-check = (
    pkgs.writeShellScriptBin "interactive-check" ''
      nix run .#checks.x86_64-linux.\$1.driverInteractive
    ''
  );
  # Builds the wasm bundle into target/web-dist (embedded by `plexure web`).
  build-web = pkgs.writeShellScriptBin "build-web" ''
    set -euo pipefail
    cargo build --release --package plexure-web --target wasm32-unknown-unknown
    rm -rf target/web-dist.new
    wasm-bindgen --target web --no-typescript --out-dir target/web-dist.new --out-name plexure_web \
      target/wasm32-unknown-unknown/release/plexure_web.wasm
    cp crates/plexure-web/index.html crates/plexure-web/pyodide_worker.js target/web-dist.new/
    # Left alone if nothing changed, so that plexure-cli is not rebuilt.
    if diff -rq target/web-dist.new target/web-dist > /dev/null 2>&1; then
      rm -rf target/web-dist.new
    else
      rm -rf target/web-dist
      mv target/web-dist.new target/web-dist
    fi
  '';
  # Writes the license notices into target/ (embedded in the UI).
  build-licenses = pkgs.writeShellScriptBin "build-licenses" ''
    exec bash scripts/third-party-licenses.sh target/third-party-licenses.txt
  '';
  # Builds the Python module into python/plexure, for the Plexure worker and tests.
  build-py = pkgs.writeShellScriptBin "build-py" ''
    set -euo pipefail
    cargo build --package plexure-py --features extension-module
    cp target/debug/lib_plexure.so python/plexure/_plexure.abi3.so
  '';
  # Builds the Pyodide distribution for browser nodes into target/pyodide.
  # With cargo rather than as the package `plexure-pyodide`, to rebuild only what
  # changed. It lacks the license notices.
  build-pyodide = pkgs.writeShellScriptBin "build-pyodide" ''
    set -euo pipefail
    # Emscripten writes into its cache, which therefore is a copy per version.
    em_cache="$PWD/target/em-cache/${baseNameOf pyodide.emscripten}"
    if [ ! -d "$em_cache" ]; then
      rm -rf target/em-cache
      mkdir -p target/em-cache
      cp -r ${pyodide.emscripten}/emscripten/cache "$em_cache.new"
      chmod -R u+w "$em_cache.new"
      mv "$em_cache.new" "$em_cache"
    fi
    rm -rf target/pyodide-wheel
    # nix sets _PYTHON_HOST_PLATFORM, which would override the platform tag.
    env -u _PYTHON_HOST_PLATFORM -u PYO3_PYTHON \
      EM_CONFIG=${pyodide.emscripten}/em-config EM_CACHE="$em_cache" \
      PATH="${pyodide.emscripten}/emscripten:$PATH" \
      PYO3_CROSS_PYTHON_VERSION=${pyodide.pythonVersion} \
      MATURIN_PYEMSCRIPTEN_PLATFORM_VERSION=${pyodide.platformVersion} \
      maturin build --release --locked \
        --target wasm32-unknown-emscripten \
        --interpreter python${pyodide.pythonVersion} --out target/pyodide-wheel
    wheel=$(echo target/pyodide-wheel/*.whl)
    # A link into the nix store, as earlier versions of this made.
    if [ -L target/pyodide ]; then rm target/pyodide; fi
    rm -rf target/pyodide
    mkdir -p target/pyodide
    ln -s ${pyodide.base}/* target/pyodide/
    cp "$wheel" target/pyodide/
    printf '{"version": "%s", "wheel": "%s"}\n' ${common.version} "$(basename "$wheel")" \
      > target/pyodide/plexure.json
  '';
  # Builds everything and runs the browser tests against the dev build.
  e2e = pkgs.writeShellScriptBin "e2e" ''
    set -euo pipefail
    build-web
    build-py
    build-pyodide
    cargo build --package plexure-cli
    PLEXURE_PYODIDE="$PWD/target/pyodide" PYTHONPATH="$PWD/python" PLEXURE_BIN=target/debug/plexure pytest tests/e2e "$@"
  '';
in
craneLib.devShell {
  # The tools of CI (`nix/devshells/ci.nix`): the same for CI and for the developer.
  inputsFrom = [ flake.devShells.${system}.ci ];

  packages =
    gstreamer.libraries
    ++ (with pkgs; [
      nixd
      cargo-edit
      cargo-release
      interactive-check
      build-web
      build-py
      build-licenses
      build-pyodide
      cargo-about
      jq
      e2e
      rust-analyzer
      maturin
      python
      uv
      ruff
      basedpyright
      wasm-bindgen-cli
      mcp-nixos
      nixfmt
      taplo
      prettier
    ]);

  env = gstreamer.env // {
    PYO3_PYTHON = "${python}/bin/python3";
    PLAYWRIGHT_BROWSERS_PATH = "${pkgs.playwright-driver.browsers}";
    PLAYWRIGHT_SKIP_VALIDATE_HOST_REQUIREMENTS = "true";
    # Lets `cargo run -- ui` find GL / wayland / x11 libraries.
    LD_LIBRARY_PATH = pkgs.lib.makeLibraryPath common.runtimeLibs;
  };

  shellHook = ''
    # Where the system has no OpenGL driver, Mesa's, for the tests of ImGui views,
    # which render without a window (ImmVision crashes without).
    if [ ! -d /run/opengl-driver/share/glvnd/egl_vendor.d ] && [ ! -d /usr/share/glvnd/egl_vendor.d ]; then
      export __EGL_VENDOR_LIBRARY_DIRS=${pkgs.mesa}/share/glvnd/egl_vendor.d
    fi
    if command -v jj > /dev/null; then
      jj config set --repo fix.tools.treefmt.command '["nix", "fmt", "--", "--stdin", "$path"]'
      jj config set --repo fix.tools.treefmt.patterns '["glob:**/*.rs", "glob:**/*.nix", "glob:**/*.toml", "glob:**/*.json", "glob:**/*.jsonc", "glob:**/*.yaml", "glob:**/*.yml", "glob:**/*.html"]'
    fi
  '';
}
