import json
import os
import re
import subprocess

import pytest

PLEXURE_BIN = os.environ.get("PLEXURE_BIN", "plexure")


GRAPH = {
    "nodes": [
        {"id": 0, "name": "compute", "doc": "Some very complex computation",
         "inputs": [], "returns": "int"},
        {"id": 1, "name": "answer", "doc": None, "returns": "str",
         "inputs": [{"name": "value", "ty": "int",
                     "binding": {"kind": "node", "node": 0}}]},
    ],
    "parameters": [],
}


@pytest.fixture(scope="session")
def graph_file(tmp_path_factory):
    path = tmp_path_factory.mktemp("graph") / "graph.json"
    path.write_text(json.dumps(GRAPH))
    return path


@pytest.fixture(scope="session")
def base_url(graph_file):
    """Starts `plexure web` on a free port and yields its URL."""
    proc = subprocess.Popen(
        [PLEXURE_BIN, "web", "--port", "0", str(graph_file)],
        stdout=subprocess.PIPE,
        text=True,
    )
    try:
        line = proc.stdout.readline()
        match = re.search(r"http://\S+", line)
        assert match, f"unexpected output from plexure web: {line!r}"
        yield match.group(0)
    finally:
        proc.terminate()
        proc.wait(timeout=10)


@pytest.fixture(scope="session")
def browser_type_launch_args(browser_type_launch_args):
    # egui needs WebGL: use software rendering so this works without a GPU,
    # and disable the sandbox for CI / nix build sandboxes.
    return {
        **browser_type_launch_args,
        "args": [
            "--no-sandbox",
            "--use-gl=angle",
            "--use-angle=swiftshader",
            "--enable-unsafe-swiftshader",
            "--ignore-gpu-blocklist",
        ],
    }
