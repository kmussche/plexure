"""The worker process behind `plexure ui|web`, and `plexure.show()`."""

import json
import os
import subprocess
import sys
from pathlib import Path

import pytest

import plexure

SCRIPT = """
import plexure
from plexure import bind, node

@node()
def numbers(n: int) -> list:
    print("on stdout")
    return list(range(n))

@node()
@bind(values=numbers)
def total(values: list) -> str:
    return sum(values)

plexure.show()  # does nothing while plexure imports the script
"""


@pytest.fixture
def start(tmp_path):
    """Starts a worker for the given source; returns it and its first event."""
    workers = []

    def start(source):
        script = tmp_path / "nodebook.py"
        script.write_text(source)
        env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
        worker = subprocess.Popen(
            [sys.executable, "-m", "plexure._worker", str(script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            text=True,
            env=env,
        )
        workers.append(worker)
        return worker, receive(worker)

    yield start
    for worker in workers:
        worker.kill()
        worker.wait()


def receive(worker):
    return json.loads(worker.stdout.readline())


def send(worker, **request):
    worker.stdin.write(json.dumps(request) + "\n")
    worker.stdin.flush()


def test_runs_nodes_and_passes_results_on(start):
    worker, loaded = start(SCRIPT)
    assert loaded["event"] == "loaded"
    assert [n["name"] for n in loaded["graph"]["nodes"]] == ["numbers", "total"]

    n = {"kind": "value", "name": "n", "ty": "int", "text": "4"}
    send(worker, op="run", run=1, node=0, args=[n])
    assert receive(worker) == {
        "event": "done",
        "run": 1,
        "output": {"text": "[0, 1, 2, 3]", "ty": "list", "mismatch": False},
    }
    values = {"kind": "result", "name": "values", "run": 1}
    send(worker, op="run", run=2, node=1, args=[values])
    assert receive(worker)["output"] == {"text": "6", "ty": "int", "mismatch": True}

    # A forgotten result cannot be used anymore.
    send(worker, op="forget", runs=[1])
    send(worker, op="run", run=3, node=1, args=[values])
    assert receive(worker)["event"] == "failed"

    worker.stdin.close()
    assert worker.wait(timeout=10) == 0


def test_unsendable_characters_are_escaped(start):
    worker, _ = start(
        "import plexure\n@plexure.node()\ndef f() -> str:\n    return chr(0xDC80)\n"
    )
    send(worker, op="run", run=1, node=0, args=[])
    assert receive(worker)["output"]["text"] == "\\udc80"


def test_import_errors_are_reported(start):
    _, event = start("raise RuntimeError('boom')\n")
    assert event["event"] == "load_error"
    assert "Traceback" in event["error"]
    assert "RuntimeError: boom" in event["error"]


def test_show_needs_a_script(monkeypatch):
    monkeypatch.delenv("PLEXURE_WORKER", raising=False)
    monkeypatch.delattr(sys.modules["__main__"], "__file__", raising=False)
    with pytest.raises(RuntimeError, match="script file"):
        plexure.show()
