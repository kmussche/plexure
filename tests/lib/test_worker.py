"""The worker process behind `plexure ui|web`, and `plexure.show()`."""

import array
import base64
import importlib.util
import json
import os
import signal
import subprocess
import sys
import threading
import time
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

plexure.show()  # does nothing while Plexure imports the script
"""


@pytest.fixture
def start(tmp_path):
    """Starts a worker for the given source; returns it and its first event."""
    workers = []

    def start(source, stderr=None):
        script = tmp_path / "nodebook.py"
        script.write_text(source)
        env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
        worker = subprocess.Popen(
            [sys.executable, "-m", "plexure._worker", str(script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            # Read by whoever asks for it: else it would fill up.
            stderr=stderr,
            text=True,
            env=env,
        )
        workers.append(worker)
        return worker, receive(worker)

    yield start
    for worker in workers:
        worker.kill()
        worker.wait()


def require(module):
    """Skips without ``module``, which only the worker imports: nixpkgs' numpy
    crashes when imported after its polars, which other tests have imported here."""
    if importlib.util.find_spec(module) is None:
        pytest.skip(f"{module} is not installed")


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
        "output": {
            "text": "[0, 1, 2, 3]",
            "ty": "list",
            "mismatch": False,
            "tree": True,
        },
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


ACTION = """
import plexure

@plexure.node(confirm=True)
def upload():
    pass

@plexure.node()
@plexure.bind(uploaded=upload)
def notify(uploaded: None) -> str:
    return repr(uploaded)
"""


def test_a_node_bound_to_an_action_is_given_none(start):
    worker, loaded = start(ACTION)
    assert loaded["event"] == "loaded"

    send(worker, op="run", run=1, node=0, args=[])
    assert receive(worker)["output"] == {
        "text": "None",
        "ty": "NoneType",
        "mismatch": False,
    }
    uploaded = {"kind": "result", "name": "uploaded", "run": 1}
    send(worker, op="run", run=2, node=1, args=[uploaded])
    assert receive(worker)["output"]["text"] == "None"


SLOW = """
import time

import plexure
from plexure import node

@node()
def slow(seconds: float) -> float:
    time.sleep(seconds)
    return seconds

@node()
def quick() -> int:
    return 1
"""


def test_the_runs_it_has_are_those_received_and_not_yet_reported(start):
    worker, loaded = start(SLOW)
    assert loaded["event"] == "loaded"
    seconds = {"kind": "value", "name": "seconds", "ty": "float", "text": "1.5"}
    send(worker, op="run", run=1, node=0, args=[seconds])
    send(worker, op="run", run=2, node=1, args=[])
    # What was received is there, whether it computes or waits; the one which
    # was reported is not. Events come in the order they were written, so the
    # answer which leaves out run 2 comes after its result.
    events = []
    while True:
        send(worker, op="underway", id=len(events) + 10)
        events.append(receive(worker))
        while events[-1]["event"] != "underway":
            events.append(receive(worker))
        if 2 not in events[-1]["runs"]:
            break
    assert events[-1]["runs"] == [1]
    assert any(e["event"] == "done" and e["run"] == 2 for e in events)
    # Once reported, a run is gone from the answer.
    assert receive(worker)["run"] == 1
    send(worker, op="underway", id=99)
    assert receive(worker) == {"event": "underway", "id": 99, "runs": []}

    # Also runs which only take a result, and which fail, are accounted for.
    send(worker, op="run", run=3, node=0, args=[])
    assert receive(worker)["event"] == "failed"
    send(worker, op="underway", id=100)
    assert receive(worker)["runs"] == []


def test_a_diagnosis_says_where_the_threads_of_runs_are(start):
    worker, loaded = start(SLOW)
    assert loaded["event"] == "loaded"
    seconds = {"kind": "value", "name": "seconds", "ty": "float", "text": "600"}
    send(worker, op="run", run=7, node=0, args=[seconds])
    send(worker, op="diagnose", id=1)
    answer = receive(worker)
    assert (answer["event"], answer["id"], answer["runs"]) == ("diagnosed", 1, [7])
    report = answer["report"]
    assert "thread 'run 7: slow':" in report
    assert "thread 'MainThread':" in report
    assert "no thread computes" not in report


@pytest.mark.skipif(not hasattr(signal, "SIGUSR1"), reason="no SIGUSR1")
def test_a_signal_prints_where_the_threads_are(start, tmp_path):
    worker, loaded = start(SLOW, stderr=subprocess.PIPE)
    assert loaded["event"] == "loaded"
    seconds = {"kind": "value", "name": "seconds", "ty": "float", "text": "600"}
    send(worker, op="run", run=7, node=0, args=[seconds])
    send(worker, op="underway", id=1)
    receive(worker)
    worker.send_signal(signal.SIGUSR1)
    stacks = b""
    deadline = time.monotonic() + 30
    while b"in slow" not in stacks and time.monotonic() < deadline:
        stacks += os.read(worker.stderr.fileno(), 65536)
    assert b"in slow" in stacks
    assert worker.poll() is None


LITTER = """
import gc
import logging

from plexure import node

class Noisy:
    '''Garbage only the collector finds, which says so when it goes.'''

    def __init__(self):
        self.me = self

    def __del__(self):
        logging.getLogger(__name__).warning("gone")
        Noisy()

@node()
def litter() -> int:
    Noisy()
    gc.set_threshold(1)
    return 1
"""


def test_a_finalizer_which_logs_while_an_event_is_written_does_not_hang(start):
    worker, loaded = start(LITTER)
    assert loaded["event"] == "loaded"
    # Ends the reading below if the worker no longer writes.
    guard = threading.Timer(30, worker.kill)
    guard.start()
    try:
        for run in range(1, 101):
            send(worker, op="run", run=run, node=0, args=[])
            while True:
                event = receive(worker)
                if event["event"] == "done":
                    assert event["run"] == run
                    break
                assert event["event"] == "log"
    finally:
        guard.cancel()


def test_a_result_which_cannot_be_described_in_json_fails_instead_of_never_arriving():
    # The server reads no NaN: a line with one is never answered.
    from plexure._worker import Worker

    worker = Worker(None)
    done = {"event": "done", "run": 4, "output": {"text": "", "min": float("nan")}}
    line = json.loads(worker.encode(done))
    assert line["event"] == "failed" and line["run"] == 4
    assert "cannot be described" in line["failure"]["message"]
    # What can be sent is.
    assert json.loads(worker.encode({"event": "progress", "run": 4, "n": 1.5})) == {
        "event": "progress",
        "run": 4,
        "n": 1.5,
    }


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


ARRAYS = """
import numpy as np
from plexure import bind, image, node

class Foreign:
    \"\"\"Like a torch or jax array: only the array interface.\"\"\"
    def __init__(self, array):
        self.array = array
    def __array__(self, dtype=None, copy=None):
        return self.array

@node()
@image(dims="Bx3xHxW", vmax=100)
def batch() -> Foreign:
    return Foreign(np.arange(2 * 3 * 2 * 4, dtype=">i2").reshape(2, 3, 2, 4))

@node()
@bind(b=batch)
def zero(b: Foreign) -> int:
    b.array[:] = 0
    return 0

@node()
@image(dims="HxW")
def half() -> np.ndarray:
    return np.array([[0.5, 1.5]], dtype=np.float16)

@node()
@image(dims="HxWx3")
def wrong_shape() -> np.ndarray:
    return np.zeros((2, 2))

@node()
@image(dims="HxW")
def complex_values() -> np.ndarray:
    return np.zeros((2, 2), dtype=complex)

@node()
@image(dims="BxHxW")
def empty() -> np.ndarray:
    return np.zeros((0, 2, 2))
"""


def run(worker, node, run, args=()):
    send(worker, op="run", run=run, node=node, args=list(args))
    event = receive(worker)
    assert event["event"] == "done", event
    return event["output"]


def fetch(worker, run, index=0):
    send(worker, op="image", id=9, query={"run": run, "index": index})
    event = receive(worker)
    assert (event["event"], event["id"]) == ("image", 9)
    return event["content"]


def values(pixels, typecode):
    data = array.array(typecode, base64.b64decode(pixels["Ok"]["data"]))
    return data.tolist()


def test_arrays_are_fetched_one_image_at_a_time(start):
    require("numpy")
    worker, loaded = start(ARRAYS)
    assert loaded["graph"]["nodes"][0]["image"]["dims"] == "Bx3xHxW"

    output = run(worker, 0, 1)
    assert output["text"] == "batch of 2 images · 4 × 2 pixels"
    assert output["image"] == {
        "dims": "Bx3xHxW",
        "batch": 2,
        "width": 4,
        "height": 2,
        "channels": 3,
        "dtype": "int16",
        "vmin": None,
        "vmax": 100.0,
    }
    # Changing the array downstream does not change what is shown.
    run(worker, 1, 2, [{"kind": "result", "name": "b", "run": 1}])
    second = fetch(worker, 1, index=1)
    assert {k: v for k, v in second["Ok"].items() if k != "data"} == {
        "dtype": "int16",
        "width": 4,
        "height": 2,
        "channels": 3,
    }
    # Channels last, little endian: pixel (x 0, y 0) of the second image first.
    assert values(second, "h")[:6] == [24, 32, 40, 25, 33, 41]
    assert "no image 2" in fetch(worker, 1, index=2)["Err"]

    send(worker, op="forget", runs=[1])
    assert "no longer available" in fetch(worker, 1)["Err"]

    output = run(worker, 2, 3)
    assert output["image"]["dtype"] == "float16"
    pixels = fetch(worker, 3)
    assert (pixels["Ok"]["dtype"], values(pixels, "f")) == ("float32", [0.5, 1.5])


def test_arrays_that_are_no_image_say_why(start):
    require("numpy")
    worker, _ = start(ARRAYS)
    for node_id, why in [
        (3, "shape 2 × 2 does not match dims HxWx3"),
        (4, "complex128 cannot be shown"),
        (5, "batch is empty"),
    ]:
        output = run(worker, node_id, node_id)
        assert why in output["image_error"]
        assert "image" not in output


GRIDS = """
import numpy as np
from plexure import bind, node

class Tensor:
    \"\"\"Like a torch tensor, which is told apart by the module of its class.\"\"\"
    __module__ = "torch"
    def __init__(self, array):
        self.array = array
        self.shape = array.shape
    def detach(self):
        return self
    def cpu(self):
        return self
    def __array__(self, dtype=None, copy=None):
        return self.array

@node()
def vector() -> np.ndarray:
    return np.array([0.1, np.nan, 2.5], dtype=np.float32)

@node()
def matrix() -> np.ndarray:
    return np.arange(6).reshape(2, 3)

@node()
def wide() -> np.ndarray:
    return np.zeros((2, 1500), dtype=np.uint8)

@node()
def tensor() -> Tensor:
    return Tensor(np.array([[True, False]]))

@node()
def cube() -> np.ndarray:
    return np.zeros((2, 2, 2))

@node()
def objects() -> np.ndarray:
    return np.array([{}, 1], dtype=object)

@node()
def scalar() -> np.ndarray:
    return np.array(3)

@node()
def nested() -> dict:
    return {"m": np.eye(2), "c": np.zeros((1, 1, 1))}

@node()
@bind(m=matrix)
def changed(m: np.ndarray) -> int:
    m[:] = 0
    return 0
"""


def test_arrays_of_one_or_two_axes_are_tables(start):
    require("numpy")
    worker, _ = start(GRIDS)

    output = run(worker, 0, 1)
    assert output["text"] == "array of shape (3,) · float32"
    assert output["table"] == {
        "rows": 3,
        "columns": [{"name": "value", "dtype": "float32"}],
        "array": True,
    }
    assert page(worker, 1) == {"Ok": [["0.1"], ["nan"], ["2.5"]]}
    assert page(worker, 1, offset=2, limit=5) == {"Ok": [["2.5"]]}

    output = run(worker, 1, 2)
    assert [c["name"] for c in output["table"]["columns"]] == ["0", "1", "2"]
    assert page(worker, 2, offset=1) == {"Ok": [["3", "4", "5"]]}
    # Changing the array downstream does not change what is shown.
    run(worker, 8, 9, [{"kind": "result", "name": "m", "run": 2}])
    assert page(worker, 2, offset=1) == {"Ok": [["3", "4", "5"]]}

    # Too wide for all of it to be sent with every row.
    output = run(worker, 2, 3)
    assert len(output["table"]["columns"]) == 1000
    assert output["text"].endswith("the first 1000 columns are shown")
    assert len(page(worker, 3)["Ok"][0]) == 1000

    output = run(worker, 3, 4)
    assert output["table"]["columns"][0]["dtype"] == "bool"
    assert page(worker, 4) == {"Ok": [["True", "False"]]}


TEMPORAL = """
import datetime as dt
import numpy as np
import polars as pl
from plexure import node

@node()
def frame() -> pl.DataFrame:
    return pl.DataFrame(
        {
            "d": [dt.date(2024, 3, 1), None],
            "t": [dt.time(12, 34, 56, 123456), None],
            "at": [dt.datetime(2024, 3, 1, 12, 34, 56, 123456), None],
            "u": [1709296496123456789, None],
            "k": [dt.timedelta(milliseconds=93784500), None],
        },
        schema={
            "d": pl.Date,
            "t": pl.Time,
            "at": pl.Datetime("ns", "UTC"),
            "u": pl.Datetime("ns"),
            "k": pl.Duration("ms"),
        },
    )

@node()
def moments() -> np.ndarray:
    return np.array(["2024-03-01T12:34:56.123456789", "NaT"], dtype="datetime64[ns]")

@node()
def spans() -> np.ndarray:
    return np.array([[3600, "NaT"]], dtype="timedelta64[s]")
"""


def test_dates_and_times_are_sent_as_the_integers_the_data_keeps(start):
    pytest.importorskip("polars")
    require("numpy")
    worker, _ = start(TEMPORAL)

    output = run(worker, 0, 1)
    assert [c["dtype"] for c in output["table"]["columns"]] == [
        "Date",
        "Time",
        "Datetime(time_unit='ns', time_zone='UTC')",
        "Datetime(time_unit='ns', time_zone=None)",
        "Duration(time_unit='ms')",
    ]
    assert page(worker, 1) == {
        "Ok": [
            [
                "19783",
                "45296123456000",
                "1709296496123456000",
                "1709296496123456789",
                "93784500",
            ],
            [None] * 5,
        ]
    }

    output = run(worker, 1, 2)
    assert output["table"]["columns"] == [{"name": "value", "dtype": "datetime64[ns]"}]
    assert page(worker, 2) == {"Ok": [["1709296496123456789"], [None]]}

    run(worker, 2, 3)
    assert page(worker, 3) == {"Ok": [["3600", None]]}


def test_other_arrays_are_not_tables(start):
    require("numpy")
    worker, _ = start(GRIDS)
    for node_id in (4, 5, 6):
        assert "table" not in run(worker, node_id, node_id)
    # Inside structured values, arrays are tables of their own.
    output = run(worker, 7, 7)
    assert output["tree"] is True
    matrix, cube = tree(worker, 7)["Ok"]["children"]
    assert matrix["table"]["array"] is True
    assert "table" not in cube


PICTURES = """
from PIL import Image
from plexure import node

@node()
def rgb() -> Image.Image:
    return Image.new("RGB", (3, 2), (1, 2, 3))

@node()
def palette() -> Image.Image:
    return Image.new("RGB", (2, 1), (9, 8, 7)).convert("P")

@node()
def deep() -> Image.Image:
    return Image.new("I;16", (1, 1), 40000)

@node()
def wrong() -> Image.Image:
    return 1

@node()
def photo() -> Image.Image:
    return Image.new("RGB", (6000, 5000))
"""


def test_pil_images_are_shown_without_a_decorator(start):
    require("PIL")
    worker, loaded = start(PICTURES)
    assert loaded["graph"]["nodes"][0]["returns"] == "PIL.Image.Image"

    output = run(worker, 0, 1)
    assert (output["text"], output["mismatch"]) == ("image · 3 × 2 pixels", False)
    assert output["image"]["channels"] == 3
    assert values(fetch(worker, 1), "B") == [1, 2, 3] * 6

    output = run(worker, 1, 2)
    assert output["image"]["note"] == "PIL mode P, shown as RGB"
    assert len(values(fetch(worker, 2), "B")) == 6

    output = run(worker, 2, 3)
    assert output["image"]["dtype"] == "uint16"
    assert values(fetch(worker, 3), "H") == [40000]

    output = run(worker, 3, 4)
    assert output["mismatch"]
    assert "image" not in output

    # 30 megapixels are well within the size limit.
    assert run(worker, 4, 5)["image"]["width"] == 6000


STRUCTURES = """
from collections import namedtuple
from typing import NamedTuple, TypedDict
from plexure import bind, node

class Point(NamedTuple):
    x: int
    y: int

class Config(TypedDict):
    name: str

@node()
def nested() -> dict[str, list]:
    return {"a": [1, "two", {"deep": (None,)}], 2: Point(3, 4), "empty": {}}

@node()
@bind(d=nested)
def mutate(d: dict) -> int:
    d["a"].append(99)
    d.clear()
    return 0

@node()
def recursive() -> list:
    items = [1]
    items.append(items)
    return items

@node()
def large() -> list:
    return list(range(250))

@node()
def deep() -> dict:
    value = {}
    for _ in range(5000):
        value = {"next": value}
    return value

@node()
def named() -> Point:
    return Point(1, 2)

@node()
def typed() -> Config:
    return {"name": "x"}

@node()
def wrong() -> list:
    return {"not": "a list"}

@node()
def text() -> str:
    return ["x"]
"""


def tree(worker, run, path=(), offset=0):
    query = {"run": run, "path": list(path), "offset": offset}
    send(worker, op="value", id=3, query=query)
    event = receive(worker)
    assert (event["event"], event["id"]) == ("value", 3)
    return event["page"]


def rows(page):
    return [
        (c["key"], c["ty"], c["text"], c.get("len")) for c in page["Ok"]["children"]
    ]


def test_structured_results_are_fetched_level_by_level(start):
    worker, loaded = start(STRUCTURES)
    nodes = loaded["graph"]["nodes"]
    assert [n.get("displayable", False) for n in nodes] == [
        True,
        False,
        True,
        True,
        True,
        True,
        True,
        True,
        False,
    ]

    output = run(worker, 0, 1)
    assert output["tree"] and not output["mismatch"]
    assert output["text"] == (
        "{'a': [1, 'two', {'deep': (…,)}], 2: Point(x=3, y=4), 'empty': {}}"
    )
    # Changing it downstream does not change what is shown.
    run(worker, 1, 2, [{"kind": "result", "name": "d", "run": 1}])

    top = tree(worker, 1)
    assert top["Ok"]["item"]["len"] == 3
    assert rows(top) == [
        ("'a'", "list", "3 items", 3),
        ("2", "Point", "2 items", 2),
        ("'empty'", "dict", "0 items", 0),
    ]
    assert rows(tree(worker, 1, [0])) == [
        ("0", "int", "1", None),
        ("1", "str", "'two'", None),
        ("2", "dict", "1 item", 1),
    ]
    assert rows(tree(worker, 1, [0, 2, 0])) == [("0", "NoneType", "None", None)]
    point = tree(worker, 1, [1])["Ok"]
    assert [(c["key"], c["field"]) for c in point["children"]] == [
        ("x", True),
        ("y", True),
    ]
    # A leaf has no children.
    leaf = tree(worker, 1, [0, 0])["Ok"]
    assert (leaf["item"]["text"], leaf["children"]) == ("1", [])
    assert "no such value" in tree(worker, 1, [7])["Err"]

    send(worker, op="forget", runs=[1])
    assert "no longer available" in tree(worker, 1)["Err"]


def test_awkward_structures(start):
    worker, _ = start(STRUCTURES)
    assert run(worker, 2, 1)["text"] == "[1, [1, [1, […]]]]"
    assert rows(tree(worker, 1, [1, 1, 1]))[1] == ("1", "list", "2 items", 2)

    assert run(worker, 3, 2)["text"] == "[0, 1, 2, 3, 4, 5, …]"
    page = tree(worker, 2)["Ok"]
    assert (page["item"]["len"], len(page["children"])) == (250, 100)
    assert [c["key"] for c in tree(worker, 2, offset=200)["Ok"]["children"]][::49] == [
        "200",
        "249",
    ]

    assert run(worker, 4, 3)["tree"]
    assert tree(worker, 3, [0] * 99)["Ok"]["item"]["len"] == 1

    assert not run(worker, 5, 4)["mismatch"]
    assert not run(worker, 6, 5)["mismatch"]
    # Not as annotated, but still shown as what it is.
    wrong = run(worker, 7, 6)
    assert wrong["mismatch"] and wrong["tree"]
    text = run(worker, 8, 7)
    assert text["mismatch"] and text["tree"]


NESTED_DATA = """
import numpy as np
import polars as pl
from PIL import Image
from plexure import image, node

@node()
def mixed() -> dict:
    return {
        "frame": pl.DataFrame({"n": [2, 1]}),
        "inner": [Image.new("L", (2, 1), 7), np.zeros(3)],
    }

@node()
@image(dims="HxW", vmax=9)
def arrays() -> tuple:
    return np.full((1, 2), 5, dtype=np.uint8), {"bad": np.zeros(3)}

@node()
@image(dims="BxHxW")
def stacked() -> list:
    return [np.zeros((2, 2)), np.ones((2, 2))]
"""


def test_data_frames_and_images_inside_structures(start):
    pytest.importorskip("polars")
    require("numpy")
    require("PIL")
    worker, _ = start(NESTED_DATA)
    output = run(worker, 0, 1)
    assert output["text"] == "{'frame': DataFrame(2 × 1), 'inner': [Image, array(3)]}"

    frame = tree(worker, 1, [0])["Ok"]["item"]
    assert frame["table"]["rows"] == 2
    query = {"run": 1, "path": [0], "sort": {"column": 0, "descending": False}}
    send(worker, op="page", id=7, query=query | {"offset": 0, "limit": 10})
    assert receive(worker)["rows"] == {"Ok": [["1"], ["2"]]}

    picture, array_item = tree(worker, 1, [1])["Ok"]["children"]
    assert (picture["image"]["width"], picture["text"]) == (2, "image · 2 × 1 pixels")
    # Arrays are only images when asked for.
    assert "image" not in array_item
    assert array_item["table"]["array"] is True
    send(worker, op="image", id=9, query={"run": 1, "path": [1, 0], "index": 0})
    assert values(receive(worker)["content"], "B") == [7, 7]
    for path in ([1, 1], [0], [5]):
        send(worker, op="image", id=9, query={"run": 1, "path": path, "index": 0})
        assert "Err" in receive(worker)["content"], path

    # ``@image`` applies to the arrays inside.
    output = run(worker, 1, 2)
    assert output["tree"] and "image_error" not in output and "image" not in output
    first = tree(worker, 2)["Ok"]["children"][0]
    assert first["image"]["vmax"] == 9.0
    bad = tree(worker, 2, [1])["Ok"]["children"][0]
    assert "does not match dims" in bad["image_error"]

    # Unless the whole result can be seen as images.
    output = run(worker, 2, 3)
    assert output["image"]["batch"] == 2 and "tree" not in output


MODELS = """
from pydantic import BaseModel, ConfigDict, Field, SecretStr, computed_field
from plexure import bind, node

class Point(BaseModel):
    x: int
    y: int = 0

class Shape(BaseModel):
    model_config = ConfigDict(extra="allow")
    name: str
    points: list[Point]
    password: SecretStr = SecretStr("hunter2")
    internal: int = Field(5, repr=False)

    @computed_field
    @property
    def size(self) -> int:
        return len(self.points)

    @computed_field
    @property
    def broken(self) -> int:
        raise ValueError("no value")

@node()
def shape() -> Shape:
    return Shape(name="line", points=[Point(x=1), Point(x=2, y=3)], extra=True)

@node()
@bind(s=shape)
def first(s: Shape) -> Point:
    return s.points[0]

@node()
def shapes() -> list[Point]:
    return [Point(x=1)]

@node()
def wrong() -> Point:
    return {"x": 1}
"""


def test_pydantic_models_are_shown_field_by_field(start):
    require("pydantic")
    worker, loaded = start(MODELS)
    nodes = loaded["graph"]["nodes"]
    assert [n["returns"] for n in nodes] == ["Shape", "Point", "list[Point]", "Point"]
    assert all(n["displayable"] for n in nodes)

    # A model whose ``str`` would raise is still shown.
    output = run(worker, 0, 1)
    assert output["tree"] and not output["mismatch"]
    assert output["text"].startswith("Shape(name='line', points=[Point(x=1, y=0), ")

    page = tree(worker, 1)["Ok"]
    assert page["item"]["text"] == "6 fields"
    children = {c["key"]: c for c in page["children"]}
    assert list(children) == ["name", "points", "password", "size", "broken", "extra"]
    assert all(c["field"] for c in children.values())
    assert children["password"]["text"] == "**********"
    assert children["size"]["text"] == "2"
    assert "no value" in children["broken"]["text"]
    assert rows(tree(worker, 1, [1, 1])) == [
        ("x", "int", "2", None),
        ("y", "int", "3", None),
    ]

    # Downstream nodes get the model itself.
    s = {"kind": "result", "name": "s", "run": 1}
    output = run(worker, 1, 2, [s])
    assert (output["text"], output["mismatch"]) == ("Point(x=1, y=0)", False)

    assert run(worker, 2, 3)["text"] == "[Point(x=1, y=0)]"
    assert run(worker, 3, 4)["mismatch"]


ENUMS = """
import enum
from typing import Literal
from plexure import Parameter, bind, node

class Colour(enum.Enum):
    RED = 1
    GREEN = 2

class Mode(enum.Flag):
    READ = enum.auto()
    WRITE = enum.auto()

class Size(enum.IntEnum):
    SMALL = 1

class Name(str, enum.Enum):
    BOB = "bob"

shared = Parameter[Colour]()

@node()
@bind(c=shared)
def types(
    c: str, mode: Mode, case: Literal["x", "y"], mixed: Literal[1, None]
) -> str:
    return repr((c, mode, case, mixed))

@node()
def colour() -> Colour:
    return Colour.GREEN

@node()
def mode() -> Mode:
    return Mode.READ | Mode.WRITE

@node()
def nothing() -> Mode:
    return Mode(0)

@node()
def literal() -> Literal["x", 1]:
    return "x"

@node()
def not_literal() -> Literal["x", 1]:
    return True

@node()
def not_colour() -> Colour:
    return 2

@node()
def nested() -> dict:
    return {Colour.RED: [Size.SMALL, Name.BOB, Mode(0)]}
"""


def test_choices_are_passed_as_the_values_themselves(start):
    worker, _ = start(ENUMS)

    def choice(name, indices, multiple=False):
        return {
            "kind": "choice",
            "name": name,
            "indices": indices,
            "multiple": multiple,
        }

    args = [
        choice("c", [1]),
        choice("mode", [0, 1], multiple=True),
        choice("case", [1]),
        choice("mixed", [1]),
    ]
    assert run(worker, 0, 1, args)["text"] == (
        "(<Colour.GREEN: 2>, <Mode.READ|WRITE: 3>, 'y', None)"
    )
    args[1] = choice("mode", [], multiple=True)
    assert "<Mode: 0>" in run(worker, 0, 2, args)["text"]


def test_enum_outputs(start):
    worker, loaded = start(ENUMS)
    assert all(n["displayable"] for n in loaded["graph"]["nodes"][1:])
    expected = [
        ("Colour.GREEN", False),
        ("Mode.READ|WRITE", False),
        ("Mode(0)", False),
        ("x", False),
        ("True", True),
        ("2", True),
    ]
    for node_id, (text, mismatch) in enumerate(expected, start=1):
        output = run(worker, node_id, node_id)
        assert (output["text"], output["mismatch"]) == (text, mismatch)
        assert "tree" not in output

    assert run(worker, 7, 7)["text"] == (
        "{Colour.RED: [Size.SMALL, Name.BOB, Mode(0)]}"
    )
    assert tree(worker, 7)["Ok"]["children"][0]["key"] == "Colour.RED"
    assert [row[2] for row in rows(tree(worker, 7, [0]))] == [
        "Size.SMALL",
        "Name.BOB",
        "Mode(0)",
    ]


FIGURES = """
import threading
import time
import matplotlib
import matplotlib.pyplot as plt
from matplotlib.figure import Figure
from plexure import bind, node

@node()
def plot(width: float = 2.0) -> plt.Figure:
    fig = plt.figure(figsize=(width, 1), dpi=50, facecolor=(1, 0, 0))
    return fig

@node()
@bind(f=plot)
def title(f: plt.Figure) -> str:
    f.suptitle("changed downstream")
    return f"{matplotlib.get_backend()} {plt.get_fignums()}"

@node()
def without_pyplot() -> Figure:
    fig = Figure(figsize=(1, 1), dpi=10)
    fig.subplots().plot([1, 2])
    return fig

@node()
def wrong() -> Figure:
    return 1

@node()
def inside() -> dict[str, Figure]:
    return {"a": plt.figure(figsize=(1, 1), dpi=10), "n": 1}

def _current(seconds):
    fig = plt.figure()
    time.sleep(seconds)
    # Another node plotting meanwhile would have changed the current figure.
    assert plt.gcf() is fig
    return fig

@node()
def first() -> Figure:
    return _current(0.3)

@node()
def second() -> Figure:
    return _current(0.0)

@node()
def huge() -> Figure:
    return Figure(figsize=(1000, 1000))
"""


def test_figures_are_drawn_as_images(start):
    require("matplotlib")
    worker, loaded = start(FIGURES)
    returns = loaded["graph"]["nodes"][0]["returns"]
    assert returns == "matplotlib.figure.Figure"

    output = run(worker, 0, 1)
    assert (output["text"], output["mismatch"]) == ("plot · 200 × 100 pixels", False)
    assert output["image"]["figure"] and output["image"]["channels"] == 4
    drawn = fetch(worker, 1)
    assert values(drawn, "B")[:4] == [255, 0, 0, 255]

    # The figure itself goes downstream, but is no longer kept by pyplot; changes
    # there do not change the drawing. Nothing needs a display.
    figure = {"kind": "result", "name": "f", "run": 1}
    assert run(worker, 1, 2, [figure])["text"] == "module://plexure._backend []"
    assert fetch(worker, 1) == drawn

    assert run(worker, 2, 3)["image"]["width"] == 20
    output = run(worker, 3, 4)
    assert output["mismatch"] and "image" not in output

    output = run(worker, 4, 5)
    assert output["tree"]
    child = tree(worker, 5)["Ok"]["children"][0]
    assert child["image"]["figure"] and child["text"] == "plot · 20 × 20 pixels"
    send(worker, op="image", id=9, query={"run": 5, "path": [0], "index": 0})
    assert len(values(receive(worker)["content"], "B")) == 20 * 20 * 4


def test_plot_nodes_do_not_run_at_the_same_time(start):
    require("matplotlib")
    worker, _ = start(FIGURES)
    send(worker, op="run", run=1, node=5, args=[])
    send(worker, op="run", run=2, node=6, args=[])
    events = [receive(worker), receive(worker)]
    assert [e["event"] for e in events] == ["done", "done"], events


def test_figures_too_large_to_draw_say_why(start):
    require("matplotlib")
    worker, _ = start(FIGURES)
    output = run(worker, 7, 1)
    assert output["image_error"] and "image" not in output


def test_annotations_that_cannot_be_evaluated_later_do_not_stop_loading(start):
    source = """
from __future__ import annotations
from plexure import node

class Local(dict):
    pass

kept = Local

@node()
def f() -> Local:
    return kept(a=1)

del Local
"""
    worker, loaded = start(source)
    assert loaded["event"] == "loaded", loaded
    output = run(worker, 0, 1)
    assert output["tree"] and not output["mismatch"]


STYLED = """
import matplotlib
import matplotlib.pyplot as plt
from plexure import node

matplotlib.rcParams["lines.linewidth"] = 7.0
matplotlib.rcParams["axes.facecolor"] = "yellow"

@node()
def settings() -> str:
    rc = matplotlib.rcParams
    return f"{rc['axes.facecolor']} {rc['lines.linewidth']}"

@node()
def figure() -> plt.Figure:
    fig, axes = plt.subplots(figsize=(1, 1))
    return fig

@node()
def inside() -> list:
    return [plt.figure(figsize=(1, 1))]
"""


def test_figures_are_drawn_in_the_theme(start):
    require("matplotlib")
    worker, _ = start(STYLED)

    def done(run, name_index, dark):
        send(worker, op="run", run=run, node=name_index, args=[], dark=dark)
        event = receive(worker)
        assert event["event"] == "done", event
        return event["output"]

    def corner(run):
        query = {"run": run, "path": [], "index": 0}
        send(worker, op="image", id=run, query=query)
        data = receive(worker)["content"]["Ok"]["data"]
        return list(base64.b64decode(data)[:3])

    # What the script set stays, but for what the dark colors change.
    assert done(1, 0, False)["text"] == "yellow 7.0"
    assert done(2, 0, True)["text"] == "black 7.0"
    assert done(3, 0, True)["text"] == "black 7.0"
    assert done(4, 0, False)["text"] == "yellow 7.0"

    assert done(5, 1, True)["figures"]
    assert corner(5) == [0, 0, 0]
    assert done(6, 1, False)["figures"]
    assert corner(6) == [255, 255, 255]
    assert done(7, 2, True)["figures"]
    assert "figures" not in done(8, 0, True)


def draw(worker, id, run, backend="agg", size=None, path=()):
    """A plot drawn anew."""
    plot = {"backend": backend}
    if size is not None:
        width, height, dpi_percent = size
        plot["size"] = {"width": width, "height": height, "dpi_percent": dpi_percent}
    query = {"run": run, "path": list(path), "index": 0, "plot": plot}
    send(worker, op="image", id=id, query=query)
    return receive(worker)["content"]


def test_figures_are_drawn_anew_as_asked(start):
    require("matplotlib")
    worker, _ = start(FIGURES)
    assert run(worker, 0, 1)["image"]["width"] == 200
    answer = draw(worker, 1, 1, size=(321, 123, 100))
    assert (answer["Ok"]["width"], answer["Ok"]["height"]) == (321, 123)
    assert values(answer, "B")[:4] == [255, 0, 0, 255]
    svg = draw(worker, 2, 1, backend="svg")["Ok"]["svg"]
    # The figure's own size: 2 × 1 inches in points.
    assert 'width="144pt"' in svg and 'height="72pt"' in svg
    # The picture drawn when the node ran is still there.
    assert fetch(worker, 1)["Ok"]["width"] == 200
    assert "too large" in draw(worker, 3, 1, size=(100_000, 100_000, 100))["Err"]


def test_plots_are_drawn_as_they_were_returned(start):
    require("matplotlib")
    worker, _ = start(FIGURES)
    run(worker, 0, 1)
    before = draw(worker, 1, 1, backend="svg")["Ok"]["svg"]
    # A node downstream changes the figure it gets.
    run(worker, 1, 2, [{"kind": "result", "name": "f", "run": 1}])
    after = draw(worker, 2, 1, backend="svg")["Ok"]["svg"]
    # But for ids made from the time, nothing changed (a title would add a group).
    assert after.count("<g ") == before.count("<g ")


UNCOPYABLE = """
from matplotlib.figure import Figure
from matplotlib.ticker import FuncFormatter
from plexure import node

@node()
def plot() -> Figure:
    fig = Figure(figsize=(2, 1), dpi=50)
    fig.subplots().xaxis.set_major_formatter(FuncFormatter(lambda x, _: f"{x}!"))
    return fig
"""


def test_figures_that_cannot_be_copied_can_still_be_drawn_anew(start):
    require("matplotlib")
    worker, _ = start(UNCOPYABLE)
    run(worker, 0, 1)
    assert draw(worker, 1, 1, size=(80, 60, 100))["Ok"]["width"] == 80
    assert "<svg" in draw(worker, 2, 1, backend="svg")["Ok"]["svg"]


PLOTNINE = """
import pandas as pd
from plotnine import aes, geom_point, ggplot, theme_bw
from plexure import bind, node

DATA = pd.DataFrame({"x": [1, 2, 3], "y": [1, 4, 9]})

@node()
def plain() -> ggplot:
    return ggplot(DATA, aes("x", "y")) + geom_point()

@node()
def own_theme() -> ggplot:
    return ggplot(DATA, aes("x", "y")) + geom_point() + theme_bw()

@node()
def inside() -> dict:
    return {"a": ggplot(DATA, aes("x", "y")) + geom_point()}

@node()
def broken() -> ggplot:
    return ggplot(DATA, aes("nothing", "y")) + geom_point()

@node()
def wrong() -> ggplot:
    return 1

@node()
@bind(plot=plain)
def downstream(plot: ggplot) -> str:
    return f"{type(plot).__name__} {hasattr(plot, 'figure')}"
"""


def test_plotnine_plots_are_drawn_like_figures(start):
    require("plotnine")
    worker, loaded = start(PLOTNINE)
    assert loaded["graph"]["nodes"][0]["returns"] == "plotnine.ggplot"

    output = run(worker, 0, 1)
    assert (output["text"], output["mismatch"]) == ("plot · 1280 × 960 pixels", False)
    assert output["image"]["figure"] and output["figures"]
    drawn = draw(worker, 1, 1, size=(400, 300, 100))["Ok"]
    assert (drawn["width"], drawn["height"]) == (400, 300)
    assert "<svg" in draw(worker, 2, 1, backend="svg")["Ok"]["svg"]

    output = run(worker, 2, 2)
    assert output["tree"] and output["figures"]
    assert draw(worker, 3, 2, path=[0], size=(200, 100, 100))["Ok"]["width"] == 200

    output = run(worker, 3, 3)
    assert "nothing" in output["image_error"] and "image" not in output
    assert run(worker, 4, 4)["mismatch"]
    # Drawing does not change what goes downstream.
    argument = {"kind": "result", "name": "plot", "run": 1}
    assert run(worker, 5, 5, [argument])["text"] == "ggplot False"


def test_plotnine_plots_are_drawn_in_the_theme(start):
    require("plotnine")
    worker, _ = start(PLOTNINE)

    def drawn(run_id, node, dark):
        send(worker, op="run", run=run_id, node=node, args=[], dark=dark)
        assert receive(worker)["event"] == "done"
        data = fetch(worker, run_id)["Ok"]["data"]
        return base64.b64decode(data)

    def corner(data):
        return list(data[:3])

    def has(data, color):
        return bytes([*color, 255]) in data

    light = drawn(1, 0, False)
    assert corner(light) == [255, 255, 255]
    dark = drawn(2, 0, True)
    assert corner(dark) == [0, 0, 0]
    # The points, black by default, are white.
    assert has(light, (0, 0, 0)) and has(dark, (255, 255, 255))
    # Also when drawn anew, and the theme a node sets stays.
    again = draw(worker, 3, 2, size=(300, 200, 100))["Ok"]["data"]
    assert corner(base64.b64decode(again)) == [0, 0, 0]
    assert corner(drawn(4, 1, True)) == [255, 255, 255]
    # Switching back leaves nothing behind.
    assert drawn(5, 0, False) == light


COMPOSE = """
import pandas as pd
from plotnine import aes, geom_point, ggplot
from plotnine.composition import Beside, Compose, Stack
from plexure import bind, node

DATA = pd.DataFrame({"x": [1, 2, 3], "y": [1, 4, 9]})

def one():
    return ggplot(DATA, aes("x", "y")) + geom_point()

@node()
def beside() -> Compose:
    return one() | one()

@node()
def nested() -> Stack:
    return (one() | one()) / one()

@node()
def side() -> Beside:
    return one() | one()

@node()
def wrong() -> Compose:
    return one()

@node()
@bind(plot=beside)
def downstream(plot: Compose) -> str:
    return f"{type(plot).__name__} {hasattr(plot, 'figure')}"
"""


def test_plotnine_compositions_are_drawn_like_plots(start):
    require("plotnine")
    worker, loaded = start(COMPOSE)
    assert [n["returns"] for n in loaded["graph"]["nodes"][:3]] == [
        "plotnine.Compose"
    ] * 3

    output = run(worker, 0, 1)
    assert (output["text"], output["mismatch"]) == ("plot · 1280 × 960 pixels", False)
    assert output["image"]["figure"] and output["figures"]
    drawn = draw(worker, 1, 1, size=(400, 300, 100))["Ok"]
    assert (drawn["width"], drawn["height"]) == (400, 300)
    assert "<svg" in draw(worker, 2, 1, backend="svg")["Ok"]["svg"]
    assert not run(worker, 1, 2)["mismatch"]
    assert not run(worker, 2, 3)["mismatch"]
    # A plot is not a composition.
    assert run(worker, 3, 4)["mismatch"]
    # Drawing does not change what goes downstream.
    argument = {"kind": "result", "name": "plot", "run": 1}
    assert run(worker, 4, 5, [argument])["text"] == "Beside False"


def test_plotnine_compositions_are_drawn_in_the_theme(start):
    require("plotnine")
    worker, _ = start(COMPOSE)

    def corner(run_id, dark):
        send(worker, op="run", run=run_id, node=0, args=[], dark=dark)
        assert receive(worker)["event"] == "done"
        data = fetch(worker, run_id)["Ok"]["data"]
        return list(base64.b64decode(data)[:3])

    assert corner(1, False) == [255, 255, 255]
    assert corner(2, True) == [0, 0, 0]
    again = draw(worker, 3, 2, size=(300, 200, 100))["Ok"]["data"]
    assert list(base64.b64decode(again)[:3]) == [0, 0, 0]
    assert corner(4, False) == [255, 255, 255]


LOGGING = """
import logging
import sys

sys.path.append({library!r})
import library  # outside the directory of the script
from plexure import node

logging.basicConfig(format="%(levelname)s:%(message)s")
log = logging.getLogger(__name__)
log.info("importing %s", "now")


@node()
def work() -> int:
    log.debug("details")
    logging.debug("from the root logger")
    logging.getLogger("custom").info("named as you like")
    library.work()
    try:
        1 / 0
    except ZeroDivisionError:
        log.exception("failed")
    return 1
"""

LIBRARY = """
import logging

def work():
    logging.getLogger("library").debug("noise")
    logging.getLogger("library").warning("from the library")
"""


def test_what_is_logged_is_told(tmp_path):
    library = tmp_path / "elsewhere"
    library.mkdir()
    (library / "library.py").write_text(LIBRARY)
    directory = tmp_path / "project"
    directory.mkdir()
    script = directory / "model.py"
    script.write_text(LOGGING.format(library=str(library)))
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    with (tmp_path / "stderr").open("w") as stderr:
        worker = subprocess.Popen(
            [sys.executable, "-m", "plexure._worker", str(script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            stderr=stderr,
            text=True,
            env=env,
        )
        try:
            send(worker, op="run", run=1, node=0, args=[])
            events = [receive(worker)]
            while events[-1]["event"] != "done":
                events.append(receive(worker))
        finally:
            worker.kill()
            worker.wait()
    printed = (tmp_path / "stderr").read_text()
    records = [e["record"] for e in events if e["event"] == "log"]
    assert [(r["level_name"], r["logger"], r["node"]) for r in records] == [
        ("INFO", "model", None),
        ("DEBUG", "model", "work"),
        ("DEBUG", "root", "work"),
        ("INFO", "custom", "work"),
        ("WARNING", "library", "work"),
        ("ERROR", "model", "work"),
    ]
    # A record of a node's run says which run, one outside any does not.
    assert [r["run"] for r in records] == [None, 1, 1, 1, 1, 1]
    assert records[0]["message"] == "importing now"
    assert "ZeroDivisionError" in records[-1]["message"]
    # What the script's own handler prints is as without plexure: only warnings.
    assert "WARNING:from the library" in printed
    assert "ERROR:failed" in printed
    assert "details" not in printed
    assert "importing" not in printed


STORED = """
from plexure import bind, node

@node(persist=True, version="1")
def number() -> float:
    return 3

@node()
@bind(x=number)
def doubled(x: float) -> str:
    return repr(2 * x)

@node(persist=True, version="1")
def huge() -> float:
    return 10**400
"""


def test_results_for_a_database_are_exact_and_can_be_loaded(start):
    worker, loaded = start(STORED)
    assert loaded["event"] == "loaded"
    send(worker, op="run", run=0, node=0, args=[], dark=False)
    output = receive(worker)["output"]
    assert (output["text"], output["value"]) == ("3", {"value": "3.0"})

    send(worker, op="load", run=1, node=0, value={"value": "inf"})
    assert receive(worker)["output"] == {
        "text": "inf",
        "ty": "float",
        "mismatch": False,
    }
    arg = {"kind": "result", "name": "x", "run": 1}
    send(worker, op="run", run=2, node=1, args=[arg], dark=False)
    output = receive(worker)["output"]
    assert output["text"] == "inf" and "value" not in output

    # No float can hold it.
    send(worker, op="run", run=3, node=2, args=[], dark=False)
    assert "value" not in receive(worker)["output"]


OBJECTS = """
import numpy as np
import polars as pl
from plexure import image, node

@node(persist=True, version="1")
def frame() -> pl.DataFrame:
    return pl.DataFrame({"a": [1, 2, None]})

@node(persist="compress", version="1")
@image(dims="HxWx3")
def picture() -> np.ndarray:
    return np.arange(24, dtype="uint8").reshape(2, 4, 3)

@node(persist="inline", version="1")
def summary() -> dict:
    return {"shape": (2, 4), "weights": np.arange(3.0)}

@node(persist=True, version="1")
def odd() -> list:
    return [object()]

@node(persist=True, version="1")
def scalar() -> np.ndarray:
    return np.array(1.5)

@node(persist=True, version="1")
def wrong() -> np.ndarray:
    return [1]
"""


def test_other_results_for_a_database_are_written_and_loaded(start, tmp_path):
    for module in ("numpy", "polars", "tifffile", "PIL"):
        require(module)
    worker, loaded = start(OBJECTS)
    assert loaded["event"] == "loaded", loaded
    data = str(tmp_path / "data")

    def run(number, node):
        store = {"data": data, "folder": f"node{node}"}
        send(worker, op="run", run=number, node=node, args=[], dark=False, store=store)
        return receive(worker)["output"]

    def load(number, node, value):
        send(worker, op="load", run=number, node=node, value=value, data=data)
        return receive(worker)

    written = {}
    for node, extension in [(0, "parquet"), (1, "tiff"), (4, "npy")]:
        output = run(node, node)
        written[node] = output.pop("value")
        path = Path(data, written[node]["file"])
        assert path.is_file() and path.suffix == f".{extension}"
        assert load(10 + node, node, written[node])["output"] == output

    output = run(2, 2)
    value = output.pop("value")
    assert list(Path(data, "node2").glob("*/0.npy"))
    assert load(12, 2, value)["output"] == output

    assert "cannot be stored" in run(3, 3)["value"]["error"]
    assert run(5, 5)["value"] == {"error": "the result is not a numpy array"}
    # Without being told where, nothing is written.
    send(worker, op="run", run=20, node=0, args=[], dark=False)
    assert "value" not in receive(worker)["output"]

    # What is not there, or not of the type, fails.
    Path(data, written[0]["file"]).unlink()
    failed = load(30, 0, written[0])
    assert failed["event"] == "failed"
    assert "FileNotFoundError" in failed["failure"]["message"]
    assert load(31, 0, written[4])["event"] == "failed"
    assert load(32, 4, {"file": "../x.npy"})["event"] == "failed"


INTERACTIVE = """
import logging
import os
import matplotlib.pyplot as plt
from matplotlib.animation import FuncAnimation
from matplotlib.widgets import Slider
from plexure import node

@node()
def plot() -> plt.Figure:
    figure, axes = plt.subplots()
    figure.subplots_adjust(bottom=0.2)
    (line,) = axes.plot([0, 10], [0, 10])
    slider = Slider(figure.add_axes((0.1, 0.02, 0.8, 0.1)), "y", 0, 1, valinit=0)
    slider.on_changed(lambda v: line.set_ydata([v, v]) or figure.canvas.draw_idle())

    def key(event):
        if event.key == "e":
            raise ValueError("from a callback")
        logging.warning("typed %s, backend %s", event.key, os.environ["MPLBACKEND"])

    def scroll(event):
        axes.set_title(f"scrolled {event.step}")

    figure.canvas.mpl_connect("key_press_event", key)
    figure.keep = slider
    return figure

@node()
def moving() -> plt.Figure:
    figure, axes = plt.subplots()
    (line,) = axes.plot([0, 1], [0, 0])
    axes.set_ylim(0, 100)

    def step(i):
        line.set_ydata([i, i])
        return (line,)

    figure.animation = FuncAnimation(
        figure, step, interval=10, blit=True, cache_frame_data=False
    )
    return figure
"""


class Interactive:
    """A worker, read as bytes, as frames are followed by their pixels."""

    def __init__(self, tmp_path, source):
        script = tmp_path / "nodebook.py"
        script.write_text(source)
        env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
        self.process = subprocess.Popen(
            [sys.executable, "-m", "plexure._worker", str(script)],
            stdin=subprocess.PIPE,
            stdout=subprocess.PIPE,
            env=env,
        )
        self.logs = []
        assert self.receive()[0]["event"] == "loaded"

    def send(self, **request):
        self.process.stdin.write((json.dumps(request) + "\n").encode())
        self.process.stdin.flush()

    def receive(self):
        while True:
            event = json.loads(self.process.stdout.readline())
            if event["event"] != "log":
                return event, self.process.stdout.read(event.get("bytes", 0))
            self.logs.append(event["record"])

    def run(self, node, run):
        self.send(op="run", run=run, node=node, args=[], dark=False)
        event, _ = self.receive()
        assert event["event"] == "done", event

    def interact(self, run, *events, width=400, height=300, full=False):
        query = {
            "run": run,
            "serial": 1,
            "width": width,
            "height": height,
            "dpi_percent": 100,
            "full": full,
            "events": list(events),
        }
        self.send(op="interact", id=5, query=query)
        event, data = self.receive()
        assert (event["event"], event["id"]) == ("frame", 5), event
        frame = event["content"]["Ok"]
        if data:
            assert len(data) == frame["width"] * frame["height"] * 4
        return frame, data


@pytest.fixture
def interactive(tmp_path):
    require("matplotlib")
    worker = Interactive(tmp_path, INTERACTIVE)
    yield worker
    worker.process.kill()
    worker.process.wait()


def drag(start, end):
    return [
        {"kind": "press", "x": start[0], "y": start[1], "button": 1},
        {"kind": "motion", "x": end[0], "y": end[1]},
        {"kind": "release", "x": end[0], "y": end[1], "button": 1},
    ]


def scroll(x, y, step):
    return {"kind": "scroll", "x": x, "y": y, "step": step}


def test_interactive_plots_are_navigated(interactive):
    interactive.run(0, 1)
    first, drawn = interactive.interact(1)
    assert (first["width"], first["height"], bool(drawn)) == (400, 300, True)
    assert (first["mode"], first["timer_ms"], first["error"]) == ("none", None, None)
    # The slider's axes cannot be navigated.
    (area,) = first["axes"]
    left, top, right, bottom = area["rect"]
    middle = ((left + right) / 2, (top + bottom) / 2)

    # Nothing changed, so no pixels, unless asked for.
    assert interactive.interact(1)[1] == b""
    assert interactive.interact(1, full=True)[1] == drawn
    hover = interactive.interact(1, {"kind": "motion", "x": middle[0], "y": middle[1]})
    assert hover[0]["message"].startswith("(x, y) = (5.")

    panned = interactive.interact(
        1, {"kind": "pan"}, *drag(middle, (middle[0] + 50, middle[1]))
    )
    assert panned[0]["mode"] == "pan" and panned[1] not in (b"", drawn)
    assert interactive.interact(1, {"kind": "home"})[1] == drawn
    assert interactive.interact(1, scroll(*middle, 2))[1] not in (b"", drawn)
    assert interactive.interact(1, {"kind": "home"})[1] == drawn

    resized, data = interactive.interact(1, width=500, height=200)
    assert (resized["width"], resized["height"], bool(data)) == (500, 200, True)


def test_interactive_plots_run_callbacks_and_widgets(interactive):
    interactive.run(0, 1)
    _, drawn = interactive.interact(1)
    # The slider, below the plot.
    moved = interactive.interact(1, *drag((200, 280), (200, 280)))
    assert moved[0]["error"] is None and moved[1] not in (b"", drawn)

    key = {"kind": "key", "key": "a", "down": True, "x": 200, "y": 100}
    interactive.interact(1, key)
    # Logging is the node's; subprocesses are not given the worker's backend.
    interactive.interact(1)
    (record,) = [r for r in interactive.logs if r["message"].startswith("typed")]
    assert record["message"] == "typed a, backend Agg"
    assert record["node"] == "plot"

    failed = interactive.interact(1, {**key, "key": "e"})[0]
    assert "ValueError: from a callback" in failed["error"]
    assert interactive.interact(1, key)[0]["error"] is None


def test_plotnine_compositions_are_interactive(tmp_path):
    require("plotnine")
    worker = Interactive(tmp_path, COMPOSE)
    try:
        worker.run(0, 1)
        first, drawn = worker.interact(1)
        assert drawn and first["error"] is None and len(first["axes"]) == 2
        left, top, right, bottom = first["axes"][0]["rect"]
        middle = ((left + right) / 2, (top + bottom) / 2)
        assert worker.interact(1, scroll(*middle, 2))[1] not in (b"", drawn)
    finally:
        worker.process.kill()
        worker.process.wait()


def test_animations_run_as_ticks_arrive(interactive):
    interactive.run(1, 7)
    first, drawn = interactive.interact(7)
    assert first["timer_ms"] == 10
    seen = {drawn}
    for _ in range(3):
        time.sleep(0.02)
        _, data = interactive.interact(7, {"kind": "tick"})
        assert data
        seen.add(data)
    assert len(seen) >= 3


def test_interacting_with_what_is_gone_or_no_plot_fails(interactive):
    query = {"run": 99, "serial": 1, "width": 100, "height": 100}
    query |= {"dpi_percent": 100, "events": []}
    interactive.send(op="interact", id=1, query=query)
    event, _ = interactive.receive()
    assert "no longer available" in event["content"]["Err"]


def test_scrolling_without_a_pause_is_one_step_of_the_history(interactive):
    interactive.run(0, 1)
    first, start = interactive.interact(1)
    assert (first["back"], first["forward"]) == (False, False)
    (area,) = first["axes"]
    left, top, right, bottom = area["rect"]
    x, y = (left + right) / 2, (top + bottom) / 2

    def view(*events):
        frame, data = interactive.interact(1, *events, full=True)
        # Where the pointer was does not show in the pixels.
        return (frame["back"], frame["forward"]), data

    interactive.interact(1, scroll(x, y, 1))
    state, zoomed = view(scroll(x, y, 1))
    assert state == (True, False) and zoomed != start
    assert view({"kind": "back"}) == ((False, True), start)
    assert view({"kind": "forward"}) == ((True, False), zoomed)

    # After a pause it is a step of its own.
    time.sleep(0.7)
    _, further = view(scroll(x, y, 1))
    assert view({"kind": "back"})[1] == zoomed
    assert view({"kind": "forward"})[1] == further
    assert view({"kind": "home"})[1] == start


def test_clicks_which_move_nothing_are_no_steps(interactive):
    interactive.run(0, 1)
    first, _ = interactive.interact(1)
    left, top, right, bottom = first["axes"][0]["rect"]
    middle = ((left + right) / 2, (top + bottom) / 2)
    for events in ([], [{"kind": "pan"}]):
        frame, _ = interactive.interact(1, *events, *drag(middle, middle))
        assert (frame["back"], frame["forward"]) == (False, False)


def test_scroll_zoomed_3d_plots_go_back_home(tmp_path):
    require("matplotlib")
    source = """
import matplotlib.pyplot as plt
from plexure import node

@node()
def surface() -> plt.Figure:
    figure = plt.figure()
    figure.add_subplot(projection="3d").plot([0, 1], [0, 1], [0, 1])
    return figure
"""
    worker = Interactive(tmp_path, source)
    try:
        worker.run(0, 1)
        _, start = worker.interact(1)
        _, zoomed = worker.interact(1, scroll(200, 150, 2))
        assert zoomed not in (b"", start)
        frame, home = worker.interact(1, {"kind": "home"})
        assert home == start and frame["back"]
        # A drag rotates; home comes back from that too.
        _, rotated = worker.interact(1, *drag((150, 100), (250, 160)))
        assert rotated != start
        assert worker.interact(1, {"kind": "home"})[1] == start
    finally:
        worker.process.kill()
        worker.process.wait()


SELECTING = """
import polars as pl
import plexure

sample = plexure.Parameter[int]("sample")

@plexure.node()
@plexure.select(n=sample)
def frame() -> pl.DataFrame:
    return pl.DataFrame(
        {"n": [3, 1, 2, 1], "x": [0.5, float("nan"), None, float("inf")]}
    )
"""


def test_selected_rows_are_read_and_found_again(start):
    pytest.importorskip("polars")
    worker, loaded = start(SELECTING)
    assert loaded["graph"]["nodes"][0]["select"] == [{"column": "n", "parameter": 0}]
    send(worker, op="run", run=1, node=0, args=[])
    receive(worker)

    def row(position, sort=None):
        table = {"node": 0, "path": [], "stored": False}
        query = {"table": table, "run": 1, "sort": sort, "position": position}
        send(worker, op="row", id=7, query=query, columns=["n", "x"])
        reply = receive(worker)
        assert (reply["event"], reply["id"]) == ("row", 7)
        return reply["row"]

    ascending = {"column": 0, "descending": False}
    assert row(0) == {"Ok": {"row": 0, "values": [3, 0.5]}}
    assert row(3, ascending) == {"Ok": {"row": 0, "values": [3, 0.5]}}
    assert row(1) == {"Ok": {"row": 1, "values": [1, "nan"]}}
    assert row(2) == {"Ok": {"row": 2, "values": [2, None]}}
    assert row(3) == {"Ok": {"row": 3, "values": [1, "inf"]}}
    assert "Err" in row(4)

    def marked(mark, sort=None):
        query = {"run": 1, "sort": sort, "offset": 0, "limit": 1, "mark": mark}
        send(worker, op="page", id=8, query=query)
        return receive(worker)["marked"]

    # The row which was selected, though others have its values.
    assert marked({"run": 1, "row": 3, "values": [["n", 1]]}) == 3
    # Of another run the first with the values.
    assert marked({"run": 0, "row": 3, "values": [["n", 1]]}) == 1
    assert marked({"run": 0, "row": None, "values": [["n", 3]]}, ascending) == 3
    for x, found in [("nan", 1), (None, 2), ("inf", 3), (0.5, 0)]:
        assert marked({"run": 0, "row": None, "values": [["x", x]]}) == found
    assert marked({"run": 0, "row": None, "values": [["n", 9]]}) is None
    assert marked({"run": 0, "row": None, "values": [["gone", 1]]}) is None
    assert marked(None) is None


SETTERS = """
import enum

import matplotlib.pyplot as plt
import plexure
from plexure import Parameter, bind, node, setter

class Colour(enum.Enum):
    RED = 1
    GREEN = 2

sample = Parameter[int]("sample")
colour = Parameter[Colour]("colour")

@node()
@bind(choose=setter(sample), paint=setter(colour))
def clicks(choose: object, paint: object) -> plt.Figure:
    figure, axes = plt.subplots()
    axes.plot([0, 1])

    def pressed(event):
        if event.button == 1:
            choose(event.x > 200)
        else:
            choose(7)
            paint(Colour.GREEN)

    figure.canvas.mpl_connect("button_press_event", pressed)
    timer = figure.canvas.new_timer(interval=1)
    timer.add_callback(choose, 1)
    timer.start()
    figure.timer = timer
    return figure

@node()
@bind(choose=setter(sample))
def eager(choose: object) -> int:
    choose(1)
    return 1
"""


@pytest.fixture
def setters(tmp_path):
    require("matplotlib")
    worker = Interactive(tmp_path, SETTERS)
    yield worker
    worker.process.kill()
    worker.process.wait()


def test_setters_only_work_while_handling_the_users_events(setters):
    def call(run, node, *names):
        args = [
            {
                "kind": "setter",
                "name": name,
                "parameter": parameter,
                "ty": ty,
                "choices": choices,
            }
            for name, parameter, ty, choices in names
        ]
        setters.send(op="run", run=run, node=node, args=args, dark=False)
        return setters.receive()[0]

    colours = {"options": ["RED", "GREEN"], "multiple": False}
    sample = ("choose", 0, "int", None)
    done = call(1, 0, sample, ("paint", 1, "Colour", colours))
    assert done["event"] == "done", done
    assert setters.interact(1)[0]["set"] == []

    def press(button):
        return {"kind": "press", "x": 250, "y": 150, "button": button}

    # A bool is not an int: the callback raises, which the plot shows.
    frame = setters.interact(1, press(1))[0]
    assert "this setter takes int or None, not bool" in frame["error"]
    assert frame["set"] == []
    frame = setters.interact(1, press(3))[0]
    assert (frame["error"], frame["set"]) == (None, [[0, 7], [1, "GREEN"]])

    # Neither from timers nor while computing.
    time.sleep(0.05)
    assert setters.interact(1, {"kind": "tick"})[0]["set"] == []
    failed = call(2, 1, sample)
    assert failed["event"] == "failed"
    assert "only works while handling" in failed["failure"]["message"]


LONG = """
import threading
import time
from plexure import Cancelled, Run, SetProgress, ShouldStop, node

@node()
def slow(report: SetProgress, stop: ShouldStop, obey: bool) -> int:
    for i in range(100):
        report(i, 100)
    report(100)
    time.sleep(0.5)
    while not stop():
        time.sleep(0.01)
    return 1

@node()
def deaf(stop: ShouldStop) -> int:
    time.sleep(0.2)
    return 2

@node()
def raises(stop: ShouldStop) -> int:
    while not stop():
        time.sleep(0.01)
    raise RuntimeError("stopped")

@node()
def wrong(report: SetProgress) -> int:
    report("half")  # type: ignore[arg-type]
    return 1

@node()
def tracked(run: Run, n: int) -> int:
    total = 0
    for i in run.track(range(n)):
        total += i
    return total

@node()
def checked(run: Run) -> int:
    while True:
        run.check_cancel()
        time.sleep(0.01)
"""


def long_args(*kinds):
    names = {"progress": "report", "cancel": "stop"}
    return [{"kind": kind, "name": names[kind]} for kind in kinds]


def test_reports_progress_but_not_every_time(start):
    worker, loaded = start(LONG)
    bindings = [i["binding"] for i in loaded["graph"]["nodes"][0]["inputs"][:2]]
    assert bindings == [{"kind": "progress"}, {"kind": "cancel"}]
    obey = {"kind": "value", "name": "obey", "ty": "bool", "text": "true"}
    send(worker, op="run", run=1, node=0, args=[*long_args("progress", "cancel"), obey])
    assert receive(worker) == {"event": "progress", "run": 1, "n": 0.0, "total": 100.0}
    # The latest follows those left out.
    assert receive(worker) == {"event": "progress", "run": 1, "n": 100.0, "total": None}
    send(worker, op="cancel", runs=[1])
    assert receive(worker) == {"event": "cancelled", "run": 1}


def test_only_runs_which_were_told_to_stop_are_cancelled(start):
    worker, _ = start(LONG)
    send(worker, op="run", run=1, node=1, args=long_args("cancel"))
    send(worker, op="cancel", runs=[1])
    # It never asked, so what it returned is its result.
    assert receive(worker)["event"] == "done"

    send(worker, op="run", run=2, node=2, args=long_args("cancel"))
    send(worker, op="cancel", runs=[2])
    assert receive(worker) == {"event": "cancelled", "run": 2}

    send(worker, op="run", run=3, node=3, args=long_args("progress"))
    failed = receive(worker)
    assert failed["failure"]["message"] == "TypeError: n must be a number, not str"


def test_a_worker_left_alone_tells_runs_to_stop(start):
    worker, _ = start(LONG)
    send(worker, op="run", run=1, node=2, args=long_args("cancel"))
    worker.stdin.close()
    assert worker.wait(timeout=5) == 0


def test_a_run_has_progress_and_cancel_in_one_input(start):
    worker, loaded = start(LONG)
    tracked = loaded["graph"]["nodes"][4]
    assert tracked["inputs"][0]["binding"] == {"kind": "run"}
    assert loaded["graph"]["nodes"][5]["inputs"][0]["binding"] == {"kind": "run"}
    count = {"kind": "value", "name": "n", "ty": "int", "text": "3"}
    send(worker, op="run", run=1, node=4, args=[{"kind": "run", "name": "run"}, count])
    assert receive(worker) == {"event": "progress", "run": 1, "n": 0.0, "total": 3.0}
    seen = receive(worker)
    while seen["event"] == "progress":
        seen = receive(worker)
    assert seen["event"] == "done"

    send(worker, op="run", run=2, node=5, args=[{"kind": "run", "name": "run"}])
    send(worker, op="cancel", runs=[2])
    assert receive(worker) == {"event": "cancelled", "run": 2}


def test_run_tracks_and_stops_without_a_worker():
    from plexure import Cancelled, Run

    reports = []
    stop = False
    run = Run(lambda n, total=None: reports.append((n, total)), lambda: stop)
    assert list(run.track(iter("ab"), total=5)) == ["a", "b"]
    assert reports == [(0, 5), (1, 5), (2, 5)]
    run.total = 7
    run.advance(2)
    assert reports[-2:] == [(2, 7), (4, 7)]
    stop = True
    with pytest.raises(Cancelled):
        run.check_cancel()
    with pytest.raises(Cancelled):
        next(run.track([1]))
    assert Run.null().cancelled is False


OVERLAYS = """
import numpy as np
from plexure import Image, Rectangle, bind, image, node

@node()
def boxes() -> list:
    return [Rectangle(1, 2, 3, 4, "box")]

@node()
@image("HxW", overlay=boxes)
def own() -> Image:
    result = Image.from_numpy(np.zeros((4, 6), np.uint8))
    result.overlays.append(Rectangle(0, 0, 1, 1, color="#00ff00"))
    return result

@node()
def per_image() -> list:
    return [[Rectangle(0, 0, 1, 1)], None]

@node()
@image("BxHxW")
def batch() -> Image:
    overlays = [[Rectangle(0, 0, 1, 1)], [Rectangle(2, 2, 1, 1)]]
    return Image(np.zeros((2, 4, 4), np.uint8), overlays)

@node()
def not_shapes() -> list:
    return [1]

@node()
def no_dims() -> Image:
    return Image.from_numpy(np.zeros((4, 6), np.uint8))
"""


def shapes(worker, run, index=0):
    query = {"run": run, "index": index, "overlay": True}
    send(worker, op="image", id=7, query=query)
    event = receive(worker)
    assert (event["event"], event["id"]) == ("image", 7)
    return event["content"]


def test_overlays_of_images_and_of_nodes(start):
    require("numpy")
    worker, loaded = start(OVERLAYS)
    graph = loaded["graph"]
    assert graph["nodes"][1]["overlays"] == [0]
    assert graph["nodes"][1]["view"] == "image"

    run(worker, 0, 1)
    output = run(worker, 1, 2)
    assert output["image"]["width"] == 6
    assert not output["mismatch"]
    # The image carries its own overlays, those of nodes are asked for by run.
    [own] = fetch(worker, 2)["Ok"]["shapes"]
    assert (own["type"], own["w"], own["color"]) == ("rectangle", 1.0, "#00ff00")
    [box] = shapes(worker, 1)["Ok"]["overlay"]
    assert box == {
        "type": "rectangle",
        "x": 1.0,
        "y": 2.0,
        "w": 3.0,
        "h": 4.0,
        "label": "box",
        "color": None,
    }

    # What `str()` of each says comes with them, to be listed.
    assert shapes(worker, 1)["Ok"]["texts"] == [
        "Rectangle(x=1.0, y=2.0, w=3.0, h=4.0, label='box', color=None)"
    ]
    assert len(fetch(worker, 2)["Ok"]["texts"]) == 1

    run(worker, 2, 3)
    assert len(shapes(worker, 3, 0)["Ok"]["overlay"]) == 1
    assert shapes(worker, 3, 1)["Ok"]["overlay"] == []
    run(worker, 3, 4)
    assert fetch(worker, 4, 1)["Ok"]["shapes"][0]["x"] == 2.0

    run(worker, 4, 5)
    assert "int is not a shape" in shapes(worker, 5)["Err"]
    assert "needs @image(dims=...)" in run(worker, 5, 6)["image_error"]


ANNOTATED = """
import dataclasses
from plexure import Parameter, Rectangle, bind, image, metadata, node, query

frame = Parameter[int]("frame")

@metadata(keys=[frame], many=True)
@dataclasses.dataclass
class Box:
    where: Rectangle

@node()
@image("BxHxW", annotate=Box)
@bind(frame=frame)
def pictures(frame: int) -> object:
    return []

@node()
@bind(boxes=query(Box))
def per_image(boxes: list[list[Box]]) -> str:
    return repr([[(r.where.x, r.where.label) for r in image] for image in boxes])
"""


def test_records_are_given_as_instances(start):
    worker, loaded = start(ANNOTATED)
    assert loaded["event"] == "loaded", loaded

    def column(name, dtype, *values):
        return {"name": name, "dtype": dtype}, list(values)

    columns = [
        column("frame", "Int64", 1, 1),
        column("index", "Int64", 2, 0),
        column("x", "Float64", 1.0, 5.0),
        column("y", "Float64", 0.0, 0.0),
        column("w", "Float64", 1.0, 1.0),
        column("h", "Float64", 1.0, 1.0),
        column("label", "String", "a", None),
        column("color", "String", None, None),
    ]
    data = {"columns": [c for c, _ in columns], "values": [v for _, v in columns]}
    arg = {"kind": "annotations", "name": "boxes", "form": "nested", "data": data}
    output = run(worker, 1, 1, [arg])
    assert output["text"] == "[[(5.0, None)], [], [(1.0, 'a')]]"


def test_records_of_polygons_and_frames_have_one_column_for_the_shape(start):
    require("polars")
    source = """
import dataclasses
import polars as pl
from plexure import Polygon, bind, image, metadata, node, query

@metadata(keys=[])
@dataclasses.dataclass
class Area:
    where: Polygon
    note: str = ""

@node()
@image("HxW", annotate=Area)
def picture() -> object:
    return []

@node()
@bind(areas=query(Area))
def one(areas: Area | None) -> str:
    return repr(None if areas is None else areas.where.points)

@node()
@bind(areas=query(Area))
def framed(areas: pl.DataFrame) -> str:
    where = areas["where"]
    corner = where[0]["points"][1]
    return f"{areas.columns} {where.dtype.fields[0].dtype} {corner} {areas['note'][0]}"
"""
    worker, loaded = start(source)
    assert loaded["event"] == "loaded", loaded
    data = {
        "columns": [
            {"name": "points", "dtype": "Points"},
            {"name": "label", "dtype": "String"},
            {"name": "color", "dtype": "String"},
            {"name": "note", "dtype": "String"},
        ],
        "values": [[[[0.0, 0.0], [2.0, 0.0], [0.0, 3.0]]], [None], [None], ["n"]],
    }
    empty = {
        "columns": data["columns"],
        "values": [[] for _ in data["columns"]],
    }
    for node, form, given, expected in [
        (1, "one", data, "[(0.0, 0.0), (2.0, 0.0), (0.0, 3.0)]"),
        (1, "one", empty, "None"),
        (
            2,
            "frame",
            data,
            "['where', 'note'] List(List(Float64)) [2.0, 0.0] n",
        ),
    ]:
        arg = {"kind": "annotations", "name": "areas", "form": form, "data": given}
        assert run(worker, node, node, [arg])["text"] == expected


ANNOTATION_MODELS = """
import dataclasses
import enum
from typing import Literal

import pydantic
from plexure import Point, Rectangle, bind, image, metadata, node, query

class Access(enum.Flag):
    READ = enum.auto()
    WRITE = enum.auto()

@metadata(keys=[], many=True)
class Mark(pydantic.BaseModel):
    where: Point
    access: Access = Access.READ
    weight: float = 1.0
    kind: Literal["a", "b"] = "a"

@metadata(keys=[], many=True)
@dataclasses.dataclass
class Box:
    rect: Rectangle
    label: str = "own"

@metadata(keys=[])
@dataclasses.dataclass
class Whole:
    kind: Literal["x", "y"] = "x"
    count: int = 0

@node()
@image("HxW", annotate=[Mark, Box, Whole])
def picture() -> object:
    return []

@node()
@bind(marks=query(Mark))
def marks(marks: list[Mark]) -> str:
    return repr([(m.where.x, m.access.value, m.weight, m.kind) for m in marks])

@node()
@bind(boxes=query(Box))
def boxes(boxes: list[Box]) -> str:
    return repr([(b.rect.label, b.label) for b in boxes])

@node()
@bind(whole=query(Whole))
def whole(whole: Whole | None) -> str:
    return repr(whole)

@node()
def drawn() -> list:
    return [Box(Rectangle(0, 0, 1, 1)), Mark(where=Point(2, 2))]
"""


def test_record_models_are_built_and_drawn(start):
    require("pydantic")
    worker, loaded = start(ANNOTATION_MODELS)
    assert loaded["event"] == "loaded", loaded

    def argument(name, columns, form="list"):
        data = {
            "columns": [{"name": n, "dtype": "String"} for n, _ in columns],
            "values": [[v] for _, v in columns],
        }
        return {"kind": "annotations", "name": name, "form": form, "data": data}

    columns = [
        ("x", 3.0),
        ("y", 4.0),
        ("label", None),
        ("color", None),
        ("access", "READ|WRITE"),
        ("weight", "inf"),
        ("kind", "b"),
    ]
    output = run(worker, 1, 1, [argument("marks", columns)])
    assert output["text"] == "[(3.0, 3, inf, 'b')]"
    # A field named like a column of the shape.
    columns = [(name, 1.0) for name in "xywh"]
    columns += [("label", "shape's"), ("color", None), ("label_2", "model's")]
    output = run(worker, 2, 2, [argument("boxes", columns)])
    assert output["text"] == '[("shape\'s", "model\'s")]'
    # Without a shape, only fields.
    columns = [("kind", "y"), ("count", 2)]
    output = run(worker, 3, 3, [argument("whole", columns, "one")])
    assert output["text"] == "Whole(kind='y', count=2)"

    columns[-1] = ("access", "EXECUTE")
    send(worker, op="run", run=4, node=1, args=[argument("marks", columns)])
    assert receive(worker)["event"] == "failed"

    # Models are overlays by their shape.
    run(worker, 4, 5)
    found = shapes(worker, 5)["Ok"]["overlay"]
    assert [s["type"] for s in found] == ["rectangle", "point"]


DESCRIBED = """
import dataclasses
import numpy as np
from plexure import Parameter, Rectangle, bind, image, metadata, node

frame = Parameter[int]("frame", default=0)

@metadata(keys=[frame], many=True)
@dataclasses.dataclass
class Box:
    where: Rectangle
    count: int = 0

    def __str__(self) -> str:
        return f"Box {self.count} at {self.where.x}"

@node()
@image("HxW", annotate=Box)
@bind(frame=frame)
def picture(frame: int) -> np.ndarray:
    return np.zeros((4, 5))
"""


def test_records_are_described_by_str_of_their_models(start):
    require("numpy")
    worker, _ = start(DESCRIBED)
    rectangle = {"type": "rectangle", "x": 1, "y": 2, "w": 3, "h": 4}
    items = [
        {"key": "a", "shape": rectangle, "values": ["5"]},
        {"key": "b", "shape": rectangle, "values": ["x"]},
    ]
    send(worker, op="describe", id=9, table=0, items=items)
    event = receive(worker)
    assert (event["event"], event["id"]) == ("described", 9)
    # A text which is not a number says why, and the others are not affected.
    ok = event["texts"]["Ok"]
    assert ok[0] == "Box 5 at 1.0"
    assert ok[1].startswith("<ValueError")


PATHS = """
from pathlib import Path

from plexure import Parameter, node

@node()
def name(path: Path) -> str:
    return f"{type(path).__name__} {path.name}"

@node()
def where() -> Parameter[Path]:
    return Parameter[Path](extensions=".csv", keep_recent=2, enable_search=True)

@node(persist=True, version="1")
def below() -> Path:
    return Path("a") / "b.csv"

@node()
def text() -> Path:
    return "a"  # pyright: ignore[reportReturnType]
"""


def test_paths_are_passed_as_paths(start):
    worker, loaded = start(PATHS)
    assert loaded["graph"]["nodes"][0]["inputs"][0]["ty"] == "pathlib.Path"
    path = {"kind": "value", "name": "path", "ty": "pathlib.Path", "text": "a/b.csv"}
    assert run(worker, 0, 1, [path])["text"] == "PosixPath b.csv"
    assert run(worker, 1, 2)["parameter"] == {
        "extensions": [".csv"],
        "keep_recent": 2,
        "enable_search": True,
    }


def test_path_results_are_shown_and_stored_as_text(start):
    worker, loaded = start(PATHS)
    assert [n.get("displayable") for n in loaded["graph"]["nodes"][2:]] == [None, None]
    store = {"data": "unused", "folder": "unused"}
    send(worker, op="run", run=1, node=2, args=[], store=store)
    done = receive(worker)
    assert done["output"]["text"] == "a/b.csv"
    assert not done["output"]["mismatch"]
    assert done["output"]["value"] == {"value": "a/b.csv"}
    assert run(worker, 3, 2)["mismatch"]
    # And a stored one is a path again.
    send(worker, op="load", run=3, node=2, value={"value": "c/d"})
    assert receive(worker)["output"] == {
        "text": "c/d",
        "ty": "pathlib.Path",
        "mismatch": False,
    }


OPTIONAL_PARAMETER = """
from plexure import Parameter, bind, node

@node()
def channels(n: int) -> Parameter[int] | None:
    return Parameter[int](max=n - 1) if n > 1 else None

@node()
def strict() -> Parameter[int]:
    return None  # pyright: ignore[reportReturnType]

@node()
@bind(c=channels)
def pick(c: int | None, *, scale: int = 2) -> str:
    return repr(c)

@node()
@bind(c=channels)
def defaulted(c: int = 7) -> str:
    return repr(c)
"""


def test_a_node_returning_none_for_a_parameter_says_it_is_not_used(start):
    worker, loaded = start(OPTIONAL_PARAMETER)
    assert [p.get("optional") for p in loaded["graph"]["parameters"]] == [True, None]
    n = {"kind": "value", "name": "n", "ty": "int", "text": "1"}
    output = run(worker, 0, 1, [n])
    assert "parameter" not in output
    assert output["text"] == "None"
    n["text"] = "3"
    assert run(worker, 0, 2, [n])["parameter"] == {"max": "2"}
    # Only where the annotation says so.
    send(worker, op="run", run=3, node=1, args=[])
    assert receive(worker)["event"] == "failed"
    # What is bound to it is given nothing: None, or the default.
    absent = {"kind": "absent", "name": "c"}
    scale = {"kind": "value", "name": "scale", "ty": "int", "text": "2"}
    assert run(worker, 2, 4, [absent, scale])["text"] == "None"
    assert run(worker, 3, 5, [absent])["text"] == "7"


IMGUI = """
import plexure
from imgui_bundle import imgui
from plexure.ext.imgui import ImGui

@plexure.node()
@plexure.bind(set_level=plexure.setter(plexure.Parameter[int]()))
def view(set_level: plexure.SetValue[int]) -> ImGui:
    def draw() -> None:
        if imgui.button("press", (200, 100)):
            set_level(3)

    return ImGui(draw)

@plexure.node()
def vision() -> ImGui:
    import numpy
    from imgui_bundle import immvision

    image = numpy.full((8, 8, 3), (10, 20, 30), dtype=numpy.uint8)

    def draw() -> None:
        immvision.image_display("image", image)

    return ImGui(draw)

@plexure.node()
def broken() -> ImGui:
    def draw() -> None:
        imgui.begin_child("left open")
        raise ValueError("from draw")

    return ImGui(draw)
"""


SET_LEVEL = {
    "kind": "setter",
    "name": "set_level",
    "parameter": 0,
    "ty": "int",
    "choices": None,
}


@pytest.fixture
def imgui_worker(tmp_path):
    require("imgui_bundle")
    worker = Interactive(tmp_path, IMGUI)
    yield worker
    worker.process.kill()
    worker.process.wait()


def imgui_frame(worker, run, *events, textures=(), full=False):
    query = {
        "run": run,
        "serial": 1,
        "width": 400,
        "height": 300,
        "dpi_percent": 100,
        "full": full,
        "events": list(events),
        "held": list(textures),
    }
    worker.send(op="interact", id=5, query=query)
    event, data = worker.receive()
    frame = event["content"]["Ok"]
    if "drawn" in frame:
        draw = frame["drawn"]["content"]
        size = sum(t["width"] * t["height"] * 4 for t in draw["textures"])
        size += sum(c["vertices"] * 20 + c["indices"] * 4 for c in draw["lists"])
        assert len(data) == size == frame["drawn"]["bytes"]
    return frame


def test_imgui_views_are_drawn_and_set_parameters(imgui_worker):
    imgui_worker.send(op="run", run=1, node=0, args=[SET_LEVEL], dark=True)
    event, _ = imgui_worker.receive()
    assert event["output"]["image"]["source"] == "imgui"
    first = imgui_frame(imgui_worker, 1, full=True)
    assert first["error"] is None and first["set"] == []
    draw = first["drawn"]["content"]
    assert draw["textures"] and any(c["vertices"] for c in draw["lists"])
    have = [{"id": t["id"], "version": t["version"]} for t in draw["textures"]]
    # Looks the same: nothing is sent.
    assert "drawn" not in imgui_frame(imgui_worker, 1, textures=have)

    at = {"x": 50, "y": 40, "button": 1}
    clicked = imgui_frame(
        imgui_worker,
        1,
        {"kind": "press", **at},
        {"kind": "release", **at},
        textures=have,
    )
    ((_, value),) = clicked["set"]
    assert value == 3


def test_a_failing_draw_is_told_and_the_view_goes_on(imgui_worker):
    imgui_worker.send(op="run", run=1, node=2, args=[], dark=False)
    imgui_worker.receive()
    for _ in range(2):
        frame = imgui_frame(imgui_worker, 1, full=True)
        assert "ValueError: from draw" in frame["error"]
        assert frame["drawn"]["content"]["lists"]


def test_opengl_textures_are_read_back(imgui_worker):
    imgui_worker.send(op="run", run=1, node=1, args=[], dark=False)
    imgui_worker.receive()
    query = {"run": 1, "serial": 1, "width": 400, "height": 300}
    query |= {"dpi_percent": 100, "full": True, "events": []}
    imgui_worker.send(op="interact", id=5, query=query)
    event, data = imgui_worker.receive()
    frame = event["content"]["Ok"]
    required = os.environ.get("PLEXURE_REQUIRE_OPENGL")
    if not required and frame["error"] and "OpenGL" in frame["error"]:
        pytest.skip("no OpenGL without a window here")
    assert frame["error"] is None
    offset = 0
    for texture in frame["drawn"]["content"]["textures"]:
        size = texture["width"] * texture["height"] * 4
        # Dear ImGui's own are numbered from 1 << 30.
        if texture["id"] < 1 << 30:
            assert (texture["width"], texture["height"]) == (8, 8)
            assert data[offset : offset + 4] == bytes((10, 20, 30, 255))
            return
        offset += size
    pytest.fail("no texture of ImmVision")


def test_without_opengl_immvision_raises_and_the_view_goes_on(tmp_path, monkeypatch):
    require("imgui_bundle")
    # No driver for EGL to make a context with.
    monkeypatch.setenv("__EGL_VENDOR_LIBRARY_DIRS", str(tmp_path))
    worker = Interactive(tmp_path, IMGUI)
    try:
        worker.send(op="run", run=1, node=1, args=[], dark=False)
        worker.receive()
        for _ in range(2):
            frame = imgui_frame(worker, 1, full=True)
            assert "ImmVision needs OpenGL" in frame["error"]
            assert frame["drawn"]["content"]["lists"]
    finally:
        worker.process.kill()
        worker.process.wait()


DISPLAYS = """
import numpy as np
import plexure
from plexure import image, node

@node()
def shown(n: int) -> int:
    plexure.display(n * 2)
    plexure.display({"a": [1, 2]}, "mapping")
    for i in range(3):
        plexure.display(i, "loop")
    assert plexure.display("same", "text") == "same"
    return n

@node()
@image(dims="HxW")
def pictures() -> np.ndarray:
    plexure.display(np.zeros((3, 4)), "picture")
    plexure.display(np.zeros((3, 4, 5)), "volume")
    plexure.display(np.zeros(3), "vector")
    return np.zeros((2, 2))

@node()
def many() -> int:
    for i in range(40):
        plexure.display(i)
    plexure.display(-1, "display 2")
    return 0

@node()
def breaks() -> int:
    plexure.display(1, "before")
    raise RuntimeError("boom")

@node()
def never() -> int:
    plexure.display(1)
    return 1

def outside() -> int:
    return plexure.display(7)
"""


def events_until(worker, kind):
    events = []
    while True:
        events.append(receive(worker))
        if events[-1]["event"] == kind:
            return events


def displayed(worker, run, path=(), id=100):
    send(worker, op="value", id=id, query={"run": run, "path": list(path), "offset": 0})
    answer = receive(worker)
    assert answer["event"] == "value", answer
    return answer["page"]["Ok"]


def test_displays_values_of_a_run_as_a_tree_of_their_labels(start):
    worker, _ = start(DISPLAYS)
    n = {"kind": "value", "name": "n", "ty": "int", "text": "4"}
    send(worker, op="run", run=1, node=0, args=[n], debug=50)
    events = events_until(worker, "done")
    *debug, done = events
    assert all(e["event"] == "debug" and e["run"] == 1 for e in debug)
    assert done["output"]["text"] == "4"
    last = debug[-1]["shown"]
    assert last["count"] == 4
    assert last["figures"] is False
    assert last["text"] == "display 1=8, mapping={'a': [1, 2]}, loop=2, text='same'"

    page = displayed(worker, 50)
    assert page["item"]["len"] == 4
    keys = [(c["key"], c["field"], c["text"]) for c in page["children"]]
    assert keys == [
        ("display 1", True, "8"),
        ("mapping", True, "1 item"),
        ("loop", True, "2"),
        ("text", True, "'same'"),
    ]
    inner = displayed(worker, 50, [1])
    assert [(c["key"], c["text"]) for c in inner["children"]] == [("'a'", "2 items")]

    # The UI is told of what is displayed as of its time, by an alias.
    send(worker, op="alias", run=60, of=50)
    assert displayed(worker, 60, id=101)["item"]["len"] == 4
    send(worker, op="forget", runs=[60])
    send(worker, op="value", id=102, query={"run": 60, "path": [], "offset": 0})
    assert "Err" in receive(worker)["page"]
    assert displayed(worker, 50, id=103)["item"]["len"] == 4
    send(worker, op="forget", runs=[50])
    send(worker, op="value", id=104, query={"run": 50, "path": [], "offset": 0})
    assert "Err" in receive(worker)["page"]


def test_nothing_is_kept_without_debug_display(start):
    worker, _ = start(DISPLAYS)
    n = {"kind": "value", "name": "n", "ty": "int", "text": "4"}
    send(worker, op="run", run=1, node=0, args=[n])
    assert receive(worker)["event"] == "done"
    send(worker, op="run", run=2, node=4, args=[])
    assert receive(worker)["event"] == "done"


def test_arrays_are_images_where_the_image_decoration_says(start):
    require("numpy")
    worker, _ = start(DISPLAYS)
    send(worker, op="run", run=1, node=1, args=[], debug=9)
    *_, done = events_until(worker, "done")
    assert done["output"]["image"]["dims"] == "HxW"
    page = displayed(worker, 9)
    by_label = {c["key"]: c for c in page["children"]}
    assert by_label["picture"]["image"]["dims"] == "HxW"
    # A different number of axes is no image of the node's.
    assert "image" not in by_label["volume"]
    assert "image" not in by_label["vector"]
    assert by_label["vector"]["table"]["rows"] == 3


def test_displays_are_limited_and_labels_replace(start):
    worker, _ = start(DISPLAYS)
    send(worker, op="run", run=1, node=2, args=[], debug=9)
    *debug, done = events_until(worker, "done")
    assert done["event"] == "done"
    shown = debug[-1]["shown"]
    assert shown["count"] == 25
    assert shown["text"].endswith(" (+15 not kept)")
    page = displayed(worker, 9)
    assert len(page["children"]) == 25
    # "display 2" was displayed again, which replaced the second one.
    assert page["children"][1]["text"] == "-1"


def test_what_a_failing_run_displayed_is_there(start):
    worker, _ = start(DISPLAYS)
    send(worker, op="run", run=1, node=3, args=[], debug=9)
    events = events_until(worker, "failed")
    assert events[-2]["event"] == "debug"
    assert events[-2]["shown"]["text"] == "before=1"
    assert displayed(worker, 9)["children"][0]["text"] == "1"


def test_display_only_returns_its_value_outside_runs_with_debug_display():
    assert plexure.display(3, "outside") == 3
    with pytest.raises(TypeError, match="label must be a string"):
        plexure.display(3, 4)  # pyright: ignore[reportArgumentType]


def test_the_display_example_shows_what_it_says(start):
    require("numpy")
    require("polars")
    path = Path(__file__).parents[2] / "examples" / "display.py"
    if not path.is_file():
        pytest.skip("examples not available")
    worker, loaded = start(path.read_text())
    assert [n["name"] for n in loaded["graph"]["nodes"]] == [
        "relax",
        "picture",
        "breaks",
    ]
    send(worker, op="run", run=1, node=0, args=[], debug=10)
    *_, done = events_until(worker, "done")
    assert float(done["output"]["text"]) == pytest.approx(0.6**12)
    page = displayed(worker, 10)
    keys = [c["key"] for c in page["children"]]
    assert keys[:3] == ["error", "step 0", "step 1"]
    assert len(keys) == 13
    # Only the latest of "error".
    assert float(page["children"][0]["text"]) == pytest.approx(0.6**12)

    send(worker, op="run", run=2, node=1, args=[], debug=11)
    events_until(worker, "done")
    by_label = {c["key"]: c for c in displayed(worker, 11)["children"]}
    assert "table" in by_label["red channel (two axes: a table)"]
    assert by_label["pixels (three axes: an image)"]["image"]["dims"] == "HxWx3"
    assert by_label["means"]["table"]["rows"] == 32
    assert by_label["an Image"]["image"]["channels"] == 3

    send(worker, op="run", run=3, node=2, args=[], debug=12)
    *_, failed = events_until(worker, "failed")
    assert failed["failure"]["message"] == "RuntimeError: stopped on purpose"
    assert displayed(worker, 12)["children"][0]["text"] == "2"


def test_loaded_lists_the_project_modules_the_script_imported(start, tmp_path):
    (tmp_path / "helper.py").write_text("FACTOR = 2\n")
    installed = tmp_path / ".venv" / "site-packages"
    installed.mkdir(parents=True)
    (installed / "other.py").write_text("X = 1\n")
    _, loaded = start(
        "import sys\n"
        "sys.path.append(sys.path[0] + '/.venv/site-packages')\n"
        "import helper, other, plexure\n"
    )
    names = {Path(path).name for path in loaded["sources"]}
    assert names == {"nodebook.py", "helper.py"}


# Run in a child process: numpy is not to be imported here (see ``require``).
LAYOUT_CHECK = """
import json, sys
from plexure import _interact

def make(kind):
    if kind == "plotnine":
        import numpy as np
        import pandas as pd
        import plotnine as p9

        x = np.linspace(0, 6.28, 500)
        table = pd.DataFrame({"x": x, "sin": np.sin(x), "cos": np.cos(x)}).melt(
            id_vars="x", var_name="wave", value_name="y"
        )
        return (
            p9.ggplot(table, p9.aes("x", "y", color="wave"))
            + p9.geom_line()
            + p9.labs(title="waves")
        ).draw()
    import matplotlib.pyplot as plt

    figure, axes = plt.subplots(layout="constrained")
    axes.plot([0, 1000, 2000], [0, 0.001, 0.002])
    return figure

interaction = _interact.Interaction(make(sys.argv[1]))

def rects(width, events):
    meta, _ = interaction.handle(
        {"width": width, "height": 500, "dpi_percent": 100, "events": events}
    )
    return [[round(v) for v in axes["rect"]] for axes in meta["axes"]]

def scrolls(width):
    return [
        rects(width, [{"kind": "scroll", "x": 300 + 40 * i, "y": 200, "step": 1}])
        for i in range(4)
    ]

print(json.dumps({
    "first": rects(900, []),
    "scrolled": scrolls(900),
    "resized": rects(700, []),
    "scrolled_resized": scrolls(700),
}))
"""


def _layouts(kind):
    """The rects of the axes of a figure (``kind``) as an interactive plot: as first
    drawn, while scrolling, resized, and while scrolling again."""
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    done = subprocess.run(
        [sys.executable, "-c", LAYOUT_CHECK, kind],
        capture_output=True,
        text=True,
        env=env,
        check=True,
    )
    return json.loads(done.stdout)


def test_zooming_a_plotnine_plot_keeps_its_layout():
    require("plotnine")
    require("pandas")
    seen = _layouts("plotnine")
    assert all(rects == seen["first"] for rects in seen["scrolled"])
    assert seen["resized"] != seen["first"]
    assert all(rects == seen["resized"] for rects in seen["scrolled_resized"])


def test_zooming_keeps_a_constrained_layout():
    require("matplotlib")
    seen = _layouts("constrained")
    assert all(rects == seen["first"] for rects in seen["scrolled"])


TRANSFORMS = """
import plexure
from plexure import Parameter, bind, conditional, node, query, transform

flag = Parameter[bool]("flag")
n = Parameter[int]("n")

@node()
def rows() -> list:
    return [5, 6, 7]

@node(persist=True, version="1")
def experiment(x: float) -> float:
    return x

@node()
@bind(
    count=transform(rows, len),
    doubled=transform(n, lambda v: v * 2),
    runs=transform(query(experiment), lambda df: df.height),
    first=transform(conditional(rows, flag), lambda xs: xs[0]),
)
def report(count: int, doubled: int, runs: int, first: int | None) -> str:
    return f"{count} {doubled} {runs} {first}"

@node()
@bind(broken=transform(rows, lambda xs: xs["nope"]))
def fails(broken: int) -> int:
    return broken
"""


def test_transforms_apply_to_what_inputs_are_given(start):
    require("polars")
    worker, loaded = start(TRANSFORMS)
    assert loaded["event"] == "loaded", loaded
    send(worker, op="run", run=1, node=0, args=[])
    assert receive(worker)["event"] == "done"

    history = {
        "columns": [
            {"name": "x", "dtype": "Float64"},
            {"name": "result", "dtype": "Float64"},
        ],
        "values": [[1.0, 2.0], [1.0, 2.0]],
    }
    args = [
        {"kind": "result", "name": "count", "run": 1},
        {"kind": "value", "name": "doubled", "ty": "int", "text": "4"},
        {"kind": "history", "name": "runs", "data": history},
        {"kind": "result", "name": "first", "run": 1},
    ]
    send(worker, op="run", run=2, node=2, args=args)
    assert receive(worker)["output"]["text"] == "3 8 2 5"
    # What is given nothing is not transformed.
    args[3] = {"kind": "absent", "name": "first"}
    send(worker, op="run", run=3, node=2, args=args)
    assert receive(worker)["output"]["text"] == "3 8 2 None"

    # A failing transform fails the run, and says which input it was.
    send(worker, op="run", run=4, node=3, args=[{**args[0], "name": "broken"}])
    failed = receive(worker)
    assert failed["event"] == "failed"
    assert "the transform of input `broken` failed" in failed["failure"]["message"]
    assert "TypeError: list indices" in failed["failure"]["details"]


def interact_directly(figure, **query):
    """What ``Interaction.handle`` says about ``figure`` after a request in this process."""
    from plexure import _interact

    interaction = figure.__dict__.setdefault("_test_interaction", None)
    if interaction is None:
        interaction = _interact.Interaction(figure)
        figure.__dict__["_test_interaction"] = interaction
    request = {
        "width": 800,
        "height": 300,
        "dpi_percent": 100,
        "full": True,
        "events": [],
        **query,
    }
    return interaction.handle(request)


def image_figure():
    import matplotlib

    matplotlib.use("Agg")
    import numpy as np
    from matplotlib.figure import Figure

    figure = Figure(figsize=(4, 3))
    axes = figure.subplots()
    axes.imshow(np.arange(100.0).reshape(10, 10))
    axes.set_title("a long title\nof two lines")
    return figure


def _aspect_is_chosen_for_one_request_only():
    figure = image_figure()
    (axes,) = figure.axes
    before = (axes.get_aspect(), axes.get_adjustable(), figure.get_layout_engine())

    def width(meta):
        left, _, right, _ = meta["axes"][0]["rect"]
        return right - left

    drawn, _ = interact_directly(figure)
    fill, _ = interact_directly(figure, aspect="equal_fill")
    # The axes take nearly the whole wide area, which equal scales and a box do not.
    assert width(fill) > 0.7 * 800 > width(drawn)
    assert (axes.get_aspect(), axes.get_adjustable()) == before[:2]
    # Equal scales: the x range was extended, not stretched.
    equal, _ = interact_directly(figure, aspect="equal_fill")
    assert width(equal) == pytest.approx(width(fill))
    free, _ = interact_directly(figure, aspect="free")
    assert width(free) > 0.7 * 800
    # Back to what was drawn.
    again, _ = interact_directly(figure)
    assert width(again) == pytest.approx(width(drawn))
    assert figure.get_layout_engine() is before[2]


def _equal_scales_stay_when_zooming_with_filled_area():
    figure = image_figure()
    meta, _ = interact_directly(figure, aspect="equal_fill")
    left, top, right, bottom = meta["axes"][0]["rect"]
    middle = ((left + right) / 2, (top + bottom) / 2)
    meta, _ = interact_directly(
        figure, aspect="equal_fill", events=[scroll(*middle, 2)]
    )
    (axes,) = figure.axes
    left, top, right, bottom = meta["axes"][0]["rect"]
    xs, ys = axes.get_xlim(), axes.get_ylim()
    scale_x = (right - left) / abs(xs[1] - xs[0])
    scale_y = (bottom - top) / abs(ys[1] - ys[0])
    assert scale_x == pytest.approx(scale_y, rel=1e-3)


def _layout_is_chosen_for_one_request_only():
    figure = image_figure()
    (axes,) = figure.axes
    assert figure.get_layout_engine() is None
    drawn, _ = interact_directly(figure)
    tight, _ = interact_directly(figure, layout="tight")
    assert tight["axes"][0]["rect"] != drawn["axes"][0]["rect"]
    assert figure.get_layout_engine() is None
    # Kept at the next request with the same choice.
    kept, _ = interact_directly(figure, layout="tight")
    assert kept["axes"][0]["rect"] == tight["axes"][0]["rect"]
    constrained, _ = interact_directly(figure, layout="constrained")
    assert constrained["axes"][0]["rect"] != drawn["axes"][0]["rect"]
    back, _ = interact_directly(figure)
    assert back["axes"][0]["rect"] == drawn["axes"][0]["rect"]
    assert figure.get_layout_engine() is None
    assert axes.get_position(original=True).bounds == pytest.approx(
        (0.125, 0.11, 0.775, 0.77)
    )


def _a_resumed_animation_leaves_no_ghost():
    import numpy as np
    from matplotlib.animation import FuncAnimation
    from matplotlib.figure import Figure

    from plexure import _backend

    figure = Figure()
    _backend.FigureCanvas(figure)
    axes = figure.subplots()
    (line,) = axes.plot([0, 1], [30, 30], color="red", linewidth=4)
    axes.set_ylim(0, 100)

    def step(i):
        line.set_ydata([30 + 4 * (i % 10)] * 2)
        return (line,)

    running = FuncAnimation(figure, step, interval=1, blit=True, cache_frame_data=False)
    paused = []

    def toggle(_):
        paused[:] = [] if paused else [True]
        (running.pause if paused else running.resume)()

    figure.canvas.mpl_connect("key_press_event", toggle)

    def lines(data):
        """How many red lines cross the middle of the frame."""
        column = np.frombuffer(data, np.uint8).reshape(300, 800, 4)[:, 400]
        red = (column[:, 0] > 200) & (column[:, 1] < 80)
        return int(np.count_nonzero(red[1:] & ~red[:-1]))

    def ticks():
        for _ in range(3):
            time.sleep(0.005)
            _, data = interact_directly(figure, events=[{"kind": "tick"}])
            assert lines(data) == 1

    key = {"kind": "key", "key": "p", "down": True, "x": 400, "y": 150}
    interact_directly(figure)
    ticks()
    interact_directly(figure, events=[key])
    zoom = [{"kind": "zoom"}, *drag((150, 90), (650, 240)), {"kind": "zoom"}]
    interact_directly(figure, events=zoom)
    assert axes.get_ylim() != (0, 100)
    # Resumed, the line is shown once, also before time has passed.
    _, data = interact_directly(figure, events=[key])
    assert lines(data) == 1
    ticks()
    # Also zooming while it runs, with a tick in the same request.
    interact_directly(figure, events=[{**key, "down": False}])
    view = axes.get_ylim()
    time.sleep(0.005)
    interact_directly(figure, events=[scroll(400, 150, -1), {"kind": "tick"}])
    assert axes.get_ylim() != view
    ticks()


def _in_child(check):
    """Runs ``check`` (a function of this module) in a Python process of its own, as
    ``_layouts`` does: importing matplotlib in the process of the tests crashed the
    wheel check (a segmentation fault importing numpy)."""
    env = {
        **os.environ,
        "PYTHONPATH": os.pathsep.join(
            [str(Path(plexure.__file__).parents[1]), str(Path(__file__).parent)]
        ),
        "MPLBACKEND": "Agg",
    }
    subprocess.run(
        [sys.executable, "-c", f"import test_worker; test_worker.{check}()"],
        env=env,
        check=True,
    )


def test_aspect_of_interactive_plots_is_chosen_for_one_request_only():
    require("matplotlib")
    _in_child("_aspect_is_chosen_for_one_request_only")


def test_equal_scales_stay_when_zooming_with_filled_area():
    require("matplotlib")
    _in_child("_equal_scales_stay_when_zooming_with_filled_area")


def test_layout_of_interactive_plots_is_chosen_for_one_request_only():
    require("matplotlib")
    _in_child("_layout_is_chosen_for_one_request_only")


def test_an_animation_resumed_after_zooming_leaves_no_ghost():
    require("matplotlib")
    _in_child("_a_resumed_animation_leaves_no_ghost")


PARAMETERS = """
import enum

import plexure
from plexure import Parameters, node

class Mode(enum.Enum):
    FAST = 1
    SLOW = 2

@node()
def shown(params: Parameters, count: int = 3, mode: Mode = Mode.FAST) -> str:
    try:
        params["x"] = 1
    except TypeError:
        pass
    else:
        raise AssertionError("it can be changed")
    return repr(dict(params))
"""


def test_a_parameters_input_is_given_the_values_by_label(start):
    worker, loaded = start(PARAMETERS)
    assert loaded["event"] == "loaded"
    node = loaded["graph"]["nodes"][0]
    assert [i["binding"]["kind"] for i in node["inputs"]] == [
        "parameters",
        "implicit",
        "implicit",
    ]
    args = [
        {
            "kind": "parameters",
            "name": "params",
            "values": [
                {"kind": "value", "label": "shown.count", "ty": "int", "text": "7"},
                {
                    "kind": "choice",
                    "label": "shown.mode",
                    "node": 0,
                    "input": "mode",
                    "indices": [1],
                    "multiple": False,
                },
            ],
        },
        {"kind": "value", "name": "count", "ty": "int", "text": "7"},
        {"kind": "choice", "name": "mode", "indices": [1], "multiple": False},
    ]
    send(worker, op="run", run=1, node=0, args=args)
    event = receive(worker)
    assert event["event"] == "done", event
    assert event["output"]["text"] == "{'shown.count': 7, 'shown.mode': <Mode.SLOW: 2>}"
    worker.stdin.close()
    assert worker.wait(timeout=10) == 0


def test_parameters_is_read_only_and_a_mapping():
    values = plexure.Parameters({"a": 1})
    assert values["a"] == 1 and len(values) == 1 and list(values) == ["a"]
    assert repr(values) == "{'a': 1}"
    with pytest.raises(TypeError):
        values["b"] = 2  # type: ignore[index]


DATACLASSES = """
import dataclasses

from plexure import Rectangle, node

@dataclasses.dataclass(frozen=True, slots=True)
class Point:
    x: int
    y: int

@dataclasses.dataclass
class Fit:
    slope: float
    points: list
    hidden: int = dataclasses.field(default=0, repr=False)
    unset: int = dataclasses.field(init=False)
    again: object = None

    def __post_init__(self):
        self.again = self

@node()
def fit() -> Fit:
    return Fit(1.5, [Point(1, 2), Rectangle(0, 0, 1, 1)])
"""


def test_dataclasses_are_shown_field_by_field(start):
    worker, loaded = start(DATACLASSES)
    assert loaded["graph"]["nodes"][0]["displayable"]
    output = run(worker, 0, 1)
    assert output["tree"] and not output["mismatch"]
    top = tree(worker, 1)["Ok"]
    assert (top["item"]["ty"], top["item"]["text"]) == ("Fit", "4 fields")
    keys = [c["key"] for c in top["children"]]
    assert keys == ["slope", "points", "unset", "again"]
    assert [c["ty"] for c in top["children"]] == ["float", "list", "error", "Fit"]
    point, shape = tree(worker, 1, [1])["Ok"]["children"]
    assert (point["ty"], point["len"]) == ("Point", 2)
    # A shape of Plexure is a value of its own, not its fields.
    assert shape.get("len") is None


NESTED_FLOATS = """
import polars as pl

from plexure import node

@node()
def frame() -> pl.DataFrame:
    array = pl.Series([[1.0, 2.0]], dtype=pl.Array(pl.Float64, 2))
    return pl.DataFrame(
        {"list": [[0.1234567, float("nan"), None]], "array": array}
    )
"""


def test_the_text_of_cells_of_lists_and_arrays_of_floats(start):
    pytest.importorskip("polars")
    worker, _ = start(NESTED_FLOATS)
    columns = run(worker, 0, 1)["table"]["columns"]
    # What the UI reads the float format applies to by.
    assert [c["dtype"] for c in columns] == [
        "List(Float64)",
        "Array(Float64, shape=(2,))",
    ]
    query = {"run": 1, "sort": None, "offset": 0, "limit": 10}
    send(worker, op="page", id=7, query=query)
    assert receive(worker)["rows"] == {"Ok": [["[0.1234567, nan, None]", "[1.0, 2.0]"]]}


def test_tables_are_written_as_files(start):
    require("polars")
    require("numpy")
    worker, loaded = start(
        """
import numpy as np
import polars as pl
from plexure import node

@node()
def frame() -> pl.DataFrame:
    return pl.DataFrame({"n": [1, 2], "tags": [["a"], []]})

@node()
def times() -> np.ndarray:
    return np.array(["2024-03-01", "NaT"], dtype="datetime64[D]")

@node()
def numbers() -> np.ndarray:
    return np.array([1.0, float("inf")])
"""
    )
    assert loaded["event"] == "loaded"
    for run in (1, 2, 3):
        send(worker, op="run", run=run, node=run - 1, args=[])
        assert receive(worker)["event"] == "done"

    def written(run, format):
        query = {"run": run, "index": 0, "file": format}
        send(worker, op="image", id=7, query=query)
        content = receive(worker)["content"]
        if "Err" in content:
            return content["Err"]
        return base64.b64decode(content["Ok"]["data"])

    assert json.loads(written(1, "json")) == [
        {"n": 1, "tags": ["a"]},
        {"n": 2, "tags": []},
    ]
    assert written(1, "arrow").startswith(b"ARROW1")
    # CSV has no lists.
    assert "nested" in written(1, "csv").lower()
    assert written(2, "csv") == b"value\n2024-03-01\nNaT\n"
    assert written(3, "ndjson") == b'{"value": 1.0}\n{"value": null}\n'


SPARE = """
import os

import installed
from plexure import node

@node()
def pid() -> int:
    return os.getpid()
"""


@pytest.mark.parametrize("change", ["nothing", "upgraded", "import gone", "shadowed"])
def test_a_spare_is_used_only_while_it_cannot_make_a_difference(tmp_path, change):
    packages = tmp_path / "site-packages"
    packages.mkdir()
    log = tmp_path / "imports"
    module = f"with open({str(log)!r}, 'a') as file:\n    file.write('imported\\n')\n"
    (packages / "installed.py").write_text(module)
    (packages / "extra.py").write_text("")
    script = tmp_path / "nodebook.py"
    script.write_text(SPARE + "\nimport extra\n")
    paths = [str(Path(plexure.__file__).parents[1]), str(packages)]
    env = {**os.environ, "PYTHONPATH": os.pathsep.join(paths)}
    worker = subprocess.Popen(
        [sys.executable, "-m", "plexure._worker", str(script), "--spare"],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        env=env,
    )
    try:
        send(
            worker,
            op="prepare",
            modules=["installed", "extra"],
            sources=[str(script)],
            imports=["extra", "installed", "os", "plexure:node"],
        )
        # Once it has imported ahead, which nothing but the module says.
        deadline = time.monotonic() + 30
        while not log.exists() or not log.read_text():
            assert time.monotonic() < deadline
            time.sleep(0.01)
        # The last module of the list is imported right after.
        time.sleep(0.2)
        if change == "upgraded":
            (packages / "installed.py").write_text(module + "VALUE = 22\n")
        elif change == "import gone":
            script.write_text(SPARE)
        elif change == "shadowed":
            (tmp_path / "extra.py").write_text("")
        send(worker, op="begin")
        loaded = receive(worker)
        assert loaded["event"] == "loaded", loaded
        assert loaded["preload"].index("installed") >= 0
        assert "plexure" not in loaded["preload"]
        send(worker, op="run", run=1, node=0, args=[], dark=False)
        event = receive(worker)
        # The same process either way: a fresh one replaces it in place.
        assert event["output"]["text"] == str(worker.pid), event
        # A fresh process imports the module again.
        assert len(log.read_text().splitlines()) == (1 if change == "nothing" else 2)
    finally:
        worker.kill()
        worker.wait()


ADOPTED = """
from plexure import node
import polars as pl

@node(cache=True)
def frame() -> pl.DataFrame:
    return pl.DataFrame({"n": [1, 2, 3]})
"""


def test_a_result_of_the_worker_before_is_adopted(start):
    require("polars")
    old, _ = start(ADOPTED)
    send(old, op="run", run=1, node=0, args=[], dark=False)
    assert receive(old)["event"] == "done"
    send(old, op="export", id=1, run=1)
    data = receive(old)["data"]["Ok"]

    new, _ = start(ADOPTED)
    send(new, op="adopt", run=1, node=0, data=data)
    query = {"run": 1, "offset": 0, "limit": 10, "sort": None}
    send(new, op="page", id=2, query=query)
    page = receive(new)
    assert page["rows"]["Ok"] == [["1"], ["2"], ["3"]], page

    send(new, op="adopt", run=3, node=0, data="not a value")
    event = receive(new)
    assert (event["event"], event["run"]) == ("not_adopted", 3), event


TRACKS = """
import pathlib
import threading
import plexure
from plexure import node

HERE = pathlib.Path(__file__).parent

@node()
def reads() -> str:
    plexure.track_file(HERE / "missing")
    plexure.track_file(HERE)
    path = plexure.track_file(str(HERE / "data"))
    text = path.read_text()
    path.write_text(text + "more")
    # What it was when it was first read.
    plexure.track_file(path, watch=False)
    plexure.track_file(HERE / "log", watch=False)
    plexure.track_file(HERE / "both", watch=False)
    plexure.track_file(HERE / "both")
    return text

@node()
def breaks() -> str:
    return plexure.track_file(HERE / "missing").read_text()

@node()
def none() -> int:
    thread = threading.Thread(target=plexure.track_file, args=[HERE / "data"])
    thread.start()
    thread.join()
    return 1
"""


def test_a_run_says_which_files_it_read(start):
    worker, loaded = start(TRACKS)
    here = Path(loaded["sources"][0]).parent
    data = here / "data"
    data.write_text("text")
    before = data.stat()
    folder = here.stat()
    assert run(worker, 0, 1)["files"] == {
        "watched": {
            str(here / "missing"): None,
            str(here): f"dir:{folder.st_mtime_ns}",
            str(data): f"{before.st_mtime_ns}:4",
            str(here / "both"): None,
        },
        "unwatched": {str(here / "log"): None},
    }
    send(worker, op="run", run=2, node=1, args=[])
    event = receive(worker)
    assert event["event"] == "failed"
    assert event["failure"]["files"] == {
        "watched": {str(here / "missing"): None},
        "unwatched": {},
    }
    assert "files" not in run(worker, 2, 3)
