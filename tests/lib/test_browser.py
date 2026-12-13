"""``@node(browser=True)``: the graph, the encoding of values sent to the browser,
and what the worker says and does for it. Running in an actual browser is tested in
``tests/e2e``."""

import enum
import math
import os
import subprocess
import sys
from pathlib import Path
from typing import NamedTuple

import pytest
from test_worker import receive, require, send, start  # noqa: F401

import plexure
from plexure import _codec, bind, node


@pytest.fixture(autouse=True)
def fresh_graph():
    plexure.clear_graph()
    yield
    plexure.clear_graph()


def test_browser_nodes_are_marked_in_the_graph():
    @node()
    def a() -> int:
        return 1

    @node(browser=True)
    @bind(x=a)
    def b(x: int) -> int:
        return x

    @node(browser=True)
    @bind(x=b)
    def c(x: int) -> int:
        return x

    nodes = plexure.graph()["nodes"]
    assert [n.get("browser", False) for n in nodes] == [False, True, True]
    # Nothing changes about calling them.
    assert c(b(a())) == 1


def test_only_browser_nodes_can_be_bound_to_browser_nodes():
    @node(browser=True)
    def b() -> int:
        return 1

    with pytest.raises(ValueError, match="`c` cannot be bound to `b`"):

        @node()
        @bind(x=b)
        def c(x: int) -> int:
            return x

    assert [n["name"] for n in plexure.graph()["nodes"]] == ["b"]


def test_browser_is_a_keyword_argument():
    with pytest.raises(TypeError):
        node(True)


class Colour(enum.Enum):
    RED = "r"


class Mode(enum.Flag):
    READ = 1
    WRITE = 2


class Row(NamedTuple):
    id: int
    tags: list


def roundtrip(value):
    return _codec.decode(_codec.encode(value))


@pytest.mark.parametrize(
    "value",
    [
        None,
        True,
        10**40,
        1.0,
        float("inf"),
        "text \ud800",
        b"\x00\xff",
        Path("a/b.csv"),
        [1, (2, [3]), {}],
        {1: "a", (2, 3): None, "t": "tuple", "v": 1},
        Colour.RED,
        Mode.READ | Mode.WRITE,
        Mode(0),
        Row(1, [Colour.RED]),
    ],
)
def test_plain_values_arrive_as_they_were(value):
    result = roundtrip(value)
    assert result == value
    assert repr(result) == repr(value)
    assert type(result) is type(value)


def test_nan_arrives():
    assert math.isnan(roundtrip(float("nan")))


def test_pydantic_models_arrive():
    pydantic = pytest.importorskip("pydantic")
    global Model

    class Model(pydantic.BaseModel):
        model_config = pydantic.ConfigDict(extra="allow")
        a: int
        b: tuple = ()

    # Not validated again.
    value = Model.model_construct(a="not an int", b=(1,), c=2)
    result = roundtrip(value)
    assert type(result) is Model
    assert (result.a, result.b, result.c) == ("not an int", (1,), 2)
    assert result.model_fields_set == value.model_fields_set


class Local(list):
    pass


@pytest.mark.parametrize("value", [object(), {1, 2}, Local(), [lambda: 1], 1j])
def test_other_values_are_refused(value):
    with pytest.raises(TypeError, match="cannot be sent to another process"):
        _codec.encode(value)


def test_values_containing_themselves_and_large_ones_are_refused(monkeypatch):
    value = []
    value.append(value)
    with pytest.raises(ValueError, match="nested too deeply"):
        _codec.encode(value)
    monkeypatch.setattr(_codec, "MAX_BYTES", 100)
    with pytest.raises(ValueError, match="too large"):
        _codec.encode("x" * 200)


# The libraries are tried in a process of their own, as only that of the worker
# imports them (see ``test_worker.require``).
LIBRARIES = """
import numpy as np
from PIL import Image
import polars as pl
from plexure import _codec

def same(value):
    return _codec.decode(_codec.encode(value))

array = np.arange(6, dtype=np.int16).reshape(2, 3)
assert (same(array) == array).all() and same(array).dtype == array.dtype
assert type(same(np.float32(1.5))) is np.float32
for bad in (np.array([object()]), np.ma.masked_array([1])):
    try:
        _codec.encode(bad)
    except TypeError:
        pass
    else:
        raise AssertionError(bad)
frame = pl.DataFrame({"s": ["a" * 40, None], "l": [[1], []]})
assert same(frame).equals(frame) and same(frame).schema == frame.schema
for mode in ("RGB", "RGBA", "L", "I;16", "F", "P", "1"):
    image = Image.new(mode, (3, 2), 1)
    result = same(image)
    assert (result.mode, result.size) == (mode, (3, 2))
    assert result.tobytes() == image.tobytes()
    assert result.convert("RGBA").tobytes() == image.convert("RGBA").tobytes()
"""


def test_arrays_data_frames_and_images_arrive():
    for module in ("numpy", "PIL", "polars"):
        require(module)
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    subprocess.run([sys.executable, "-c", LIBRARIES], check=True, env=env)


SCRIPT = """
from plexure import bind, node
import helpers

@node()
def numbers() -> list:
    return [helpers.ONE, 2]

@node()
def thing() -> object:
    return object()

@node(browser=True)
@bind(values=numbers)
def total(values: list) -> int:
    return sum(values)
"""


def test_the_worker_says_what_browsers_need_and_exports_results(start, tmp_path):  # noqa: F811
    (tmp_path / "helpers.py").write_text("ONE = 1\n")
    (tmp_path / "unused.py").write_text("")
    worker, loaded = start(SCRIPT)
    browser = loaded["browser"]
    assert browser["script"] == "nodebook.py"
    # Only what was imported.
    assert sorted(browser["files"]) == ["helpers.py", "nodebook.py"]
    assert browser["files"]["helpers.py"] == "ONE = 1\n"

    for run, node_ in ((1, 0), (2, 1)):
        send(worker, op="run", run=run, node=node_, args=[])
        assert receive(worker)["event"] == "done"
    send(worker, op="export", id=1, run=1)
    data = receive(worker)["data"]["Ok"]
    assert _codec.decode(data) == [1, 2]
    send(worker, op="export", id=2, run=2)
    assert "cannot be sent" in receive(worker)["data"]["Err"]
    send(worker, op="export", id=3, run=9)
    assert "no longer available" in receive(worker)["data"]["Err"]

    # A worker in a browser is given it instead of computing it.
    send(worker, op="import", run=100, data=data)
    values = {"kind": "result", "name": "values", "run": 100}
    send(worker, op="run", run=101, node=2, args=[values])
    assert receive(worker)["output"]["text"] == "3"
    send(worker, op="import", run=102, data='{"t": "?", "v": 0}')
    values["run"] = 102
    send(worker, op="run", run=103, node=2, args=[values])
    failure = receive(worker)["failure"]
    assert "input `values` could not be received" in failure["message"]
    assert "unknown kind of value" in failure["details"]


def test_graphs_without_browser_nodes_send_no_sources(start):  # noqa: F811
    _, loaded = start("from plexure import node\n")
    assert "browser" not in loaded


PREPARE = """
import json, os, sys
from plexure import _browser

_browser.prepare(json.dumps({
    "nodebook.py": "import json, xml.dom\\nfrom email import message\\nimport helpers\\n"
    "import missing_module\\ndef f():\\n    import colorsys\\n    from . import relative",
    "helpers.py": "this is not Python",
}))
assert {"xml.dom", "email", "colorsys"} <= set(sys.modules)
# Local modules are not imported, even though one of that name could be.
assert "helpers" not in sys.modules
assert os.environ["MPLBACKEND"] == "module://plexure._backend" and os.environ["PLEXURE_WORKER"] == "1"
"""


def test_a_spare_worker_imports_the_libraries_but_not_the_sources(tmp_path):
    (tmp_path / "helpers.py").write_text("raise AssertionError('imported')")
    path = os.pathsep.join([str(Path(plexure.__file__).parents[1]), str(tmp_path)])
    env = {**os.environ, "PYTHONPATH": path}
    subprocess.run([sys.executable, "-c", PREPARE], check=True, env=env)


def test_nodes_name_workers_in_the_graph():
    @plexure.node(worker="side")
    def apart() -> int:
        return 1

    @plexure.node()
    def together() -> int:
        return 1

    workers = [n.get("worker") for n in plexure.graph()["nodes"]]
    assert workers == ["side", None]


def test_a_worker_has_a_name_and_is_not_for_browser_nodes():
    with pytest.raises(ValueError, match="cannot be empty"):
        plexure.node(worker=" ")
    with pytest.raises(ValueError, match="cannot be used with browser=True"):
        plexure.node(worker="side", browser=True)
