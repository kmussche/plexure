import contextlib
import os
import re
import subprocess

import pytest
from playwright.sync_api import expect

PLEXURE_BIN = os.environ.get("PLEXURE_BIN", "plexure")

# The checks build and run in parallel, so everything can be several times slower than
# usual: the default of 5 seconds is then too little.
expect.set_options(timeout=30_000)


NODEBOOK = """
from plexure import bind, node

@node()
def compute() -> int:
    "Some very complex computation"
    return 42

@node()
@bind(value=compute)
def answer(value: int) -> str:
    return f"The answer is {value}"
"""


@pytest.fixture(scope="session")
def script_file(tmp_path_factory):
    path = tmp_path_factory.mktemp("script") / "nodebook.py"
    path.write_text(NODEBOOK)
    return path


@contextlib.contextmanager
def serve(*args, port=0):
    """Runs `plexure web --port PORT *args` and yields its URL."""
    proc = subprocess.Popen(
        [PLEXURE_BIN, "web", "--port", str(port), *map(str, args)],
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
def base_url(script_file):
    with serve(script_file) as url:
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
