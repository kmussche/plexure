"""The worker process behind `plexure ui|web`, and `plexure.show()`."""

import array
import base64
import importlib.util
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
    return event["pixels"]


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
