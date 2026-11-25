# Runs every example script through `plexure web`, the way `nix run . -- web examples/x.py` does.
{ flake, pkgs, ... }:
let
  inherit (pkgs.stdenv.hostPlatform) system;
in
pkgs.runCommand "examples"
  {
    nativeBuildInputs = [
      pkgs.python3
      flake.packages.${system}.plexure
    ];
  }
  ''
    cp -r ${../../examples} examples
    for example in examples/*.py; do
      plexure web --port 0 "$example" > out.txt &
      pid=$!
      for _ in $(seq 50); do grep -q 'http://' out.txt && break; sleep 0.2; done
      url=$(grep -o 'http://[^ ]*' out.txt)
      python3 - "$url" <<'PY'
    import json, sys, urllib.request
    state = json.load(urllib.request.urlopen(sys.argv[1] + "/state.json"))
    assert state["error"] is None, state["error"]
    assert state["graph"]["nodes"], "example defines no nodes"
    PY
      kill $pid
      rm out.txt
    done
    touch $out
  ''
