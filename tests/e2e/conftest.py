import contextlib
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


@contextlib.contextmanager
def serve(*args):
    """Runs `plexure web --port 0 *args` and yields its URL."""
    proc = subprocess.Popen(
        [PLEXURE_BIN, "web", "--port", "0", *map(str, args)],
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
def base_url(graph_file):
    with serve(graph_file) as url:
        yield url


@pytest.fixture
def serve_script(tmp_path):
    """Serves a nodebook.py with the given source: `serve_script(source, *flags)`
    returns the script path and the URL; the script can be rewritten afterwards."""
    stack = contextlib.ExitStack()

    def start(source, *flags):
        script = tmp_path / "nodebook.py"
        script.write_text(source)
        return script, stack.enter_context(serve(*flags, script))

    with stack:
        yield start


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
