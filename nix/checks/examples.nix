# Runs every example script through `plexure web`, the way `nix run . -- web examples/x.py`
# does, and checks that what can be computed without input succeeds.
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
    # For the database of results.
    export XDG_DATA_HOME=$TMPDIR/data
    for example in examples/*.py; do
      # A library of nodes is not opened by itself.
      grep -qx 'plexure.library()' "$example" && continue
      plexure web --port 0 "$example" > out.txt &
      pid=$!
      for _ in $(seq 50); do grep -q 'http://' out.txt && break; sleep 0.2; done
      url=$(grep -o 'http://[^ ]*' out.txt)
      python3 - "$url" <<'PY'
    import json, sys, time, urllib.request
    # Nodes with parameters wait until a browser has said what to restore: nothing.
    urllib.request.urlopen(urllib.request.Request(
        sys.argv[1] + "/action",
        data=json.dumps({
            "graph_version": 0,
            "client": 0,
            "action": {"action": "restore", "file": None, "values": {}},
        }).encode(),
        headers={"content-type": "application/json"},
    ))
    # Nodes with all their inputs (e.g. from defaults) are computed right away.
    for _ in range(600):
        state = json.load(urllib.request.urlopen(sys.argv[1] + "/state.json"))
        if not state["running"]:
            break
        time.sleep(0.1)
    assert state["error"] is None, state["error"]
    assert state["graph"]["nodes"], "example defines no nodes"
    assert not state["running"], "the computations did not finish"
    storing = state["storing"]
    assert not storing["disabled"] and not storing["warnings"], storing
    for node, result in zip(state["graph"]["nodes"], state["nodes"]):
        # Browser nodes are left to browsers (see the browser tests).
        expected = ("browser",) if node.get("browser") else ("done", "waiting", "blocked", "idle", "disabled")
        assert result["state"] in expected, (node["name"], result)
        output = result.get("output", {})
        assert not output.get("mismatch"), (node["name"], output)
        assert "image_error" not in output, (node["name"], output)
        for name, entry in output.get("plugin", {}).items():
            assert "error" not in entry, (node["name"], name, entry)
    PY
      kill $pid
      rm out.txt
    done
    touch $out
  ''
