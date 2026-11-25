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


FRAMES = """
import polars as pl
from plexure import bind, node

@node()
def frame() -> pl.DataFrame:
    return pl.DataFrame({"n": [2, None, 3, 1], "s": ["b", "a", "x" * 500, None]})

@node()
@bind(df=frame)
def height(df: pl.DataFrame) -> int:
    return df.height

@node()
def wrong() -> pl.DataFrame:
    return 1
"""


def page(worker, run, sort=None, offset=0, limit=10):
    query = {"run": run, "sort": sort, "offset": offset, "limit": limit}
    send(worker, op="page", id=7, query=query)
    event = receive(worker)
    assert (event["event"], event["id"]) == ("page", 7)
    return event["rows"]


def test_data_frames_are_fetched_in_sorted_pages(start):
    pytest.importorskip("polars")
    worker, loaded = start(FRAMES)
    assert loaded["graph"]["nodes"][0]["returns"] == "polars.DataFrame"

    send(worker, op="run", run=1, node=0, args=[])
    assert receive(worker)["output"] == {
        "text": "4 rows × 2 columns",
        "ty": "DataFrame",
        "mismatch": False,
        "table": {
            "rows": 4,
            "columns": [
                {"name": "n", "dtype": "Int64"},
                {"name": "s", "dtype": "String"},
            ],
        },
    }
    assert page(worker, 1, offset=1, limit=2) == {
        "Ok": [[None, "a"], ["3", "x" * 200 + "…"]]
    }
    # Nulls come last in both directions.
    for descending, numbers in [(False, "123"), (True, "321")]:
        rows = page(worker, 1, sort={"column": 0, "descending": descending})["Ok"]
        assert [row[0] for row in rows] == [*numbers, None]
    assert page(worker, 1, offset=100) == {"Ok": []}
    assert "Err" in page(worker, 1, sort={"column": 5, "descending": False})

    # Data frames are passed downstream like any value.
    df = {"kind": "result", "name": "df", "run": 1}
    send(worker, op="run", run=2, node=1, args=[df])
    assert receive(worker)["output"]["text"] == "4"

    send(worker, op="forget", runs=[1])
    assert "no longer available" in page(worker, 1)["Err"]

    send(worker, op="run", run=3, node=2, args=[])
    assert receive(worker)["output"]["mismatch"]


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
