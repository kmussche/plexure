"""Data frames of other libraries than Polars: pandas and PyArrow."""

import os
import subprocess
import sys
from pathlib import Path

from test_worker import receive, require, send, start  # noqa: F401

import plexure

SCRIPT = """
import typing
import pandas as pd
import polars as pl
import pyarrow as pa
from plexure import bind, node

@node()
def numbers() -> pd.DataFrame:
    return pd.DataFrame(
        {"n": [2, None, 1], "when": pd.to_datetime(["2020-01-02"] * 3)},
        index=pd.Index(["b", "c", "a"], name="id"),
    )

@node()
@bind(df=numbers)
def as_polars(df: pl.DataFrame) -> str:
    return f"{type(df).__module__.split('.')[0]} {df.columns}"

@node()
@bind(df=numbers)
def as_arrow(df: pa.Table | None) -> str:
    return f"{type(df).__name__} {df.num_rows}"

@node()
@bind(df=numbers)
def as_it_is(df: typing.Any) -> str:
    return df.index.name

@node()
def table() -> pa.Table:
    return pa.table({"x": [1.5, None]})

@node()
@bind(df=table)
def as_pandas(df: pd.DataFrame) -> str:
    return f"{type(df).__name__} {list(df.x.isna())}"

@node()
def wrong() -> pd.DataFrame:
    return pl.DataFrame({"n": [1]})
"""


def requirements():
    for module in ("pandas", "polars", "pyarrow", "narwhals"):
        require(module)


def test_the_worker_shows_and_converts_them(start):  # noqa: F811
    requirements()
    worker, loaded = start(SCRIPT)
    assert loaded["event"] == "loaded", loaded
    nodes = loaded["graph"]["nodes"]
    returns = {n["name"]: n["returns"] for n in nodes}
    assert returns["numbers"] == "pandas.DataFrame"
    assert returns["table"] == "pyarrow.Table"
    index = {n["name"]: i for i, n in enumerate(nodes)}

    def run(number, name, *results):
        args = [{"kind": "result", "name": "df", "run": r} for r in results]
        send(worker, op="run", run=number, node=index[name], args=args)
        event = receive(worker)
        assert event["event"] == "done", event
        return event["output"]

    output = run(1, "numbers")
    assert output["table"]["rows"] == 3
    # The index is a column, as it says something.
    assert [c["name"] for c in output["table"]["columns"]] == ["id", "n", "when"]
    assert output["table"]["columns"][1]["dtype"] == "Float64"
    assert not output["mismatch"]

    sort = {"column": 1, "descending": True}
    query = {"run": 1, "sort": sort, "offset": 0, "limit": 10}
    send(worker, op="page", id=1, query=query)
    rows = receive(worker)["rows"]["Ok"]
    # Missing values come last.
    assert [row[:2] for row in rows] == [["b", "2.0"], ["a", "1.0"], ["c", None]]

    assert run(2, "as_polars", 1)["text"] == "polars ['id', 'n', 'when']"
    assert run(3, "as_arrow", 1)["text"] == "Table 3"
    assert run(4, "as_it_is", 1)["text"] == "id"
    assert run(5, "table")["table"]["columns"] == [{"name": "x", "dtype": "Float64"}]
    assert run(6, "as_pandas", 5)["text"] == "DataFrame [False, True]"
    assert run(7, "wrong")["mismatch"]


PARTS = """
import io, json, sys, tempfile
import pandas as pd, pyarrow as pa
from pandas.testing import assert_frame_equal
from plexure import _codec, _frames, _store
from plexure._worker import _query_frame, _table

frame = pd.DataFrame(
    {"n": pd.array([1, None], dtype="Int64"), "s": ["a", "b"]},
    index=pd.Index(["x", "y"], name="id"),
)
table = pa.table({"n": [1, None], "l": [[1.0], []]})

# Stored and sent to other processes as they are.
data = tempfile.mkdtemp()
for value in [frame, table]:
    library = _frames.library_of(value)
    about = {
        "stored_as": "frame",
        "persist_mode": "auto",
        "image": None,
        "library": library,
    }
    target = {"data": data, "folder": "f"}
    stored = _store.write(value, about, target)
    back = _store.read(stored, about, data)
    sent = _codec.decode(_codec.encode(value))
    for found in [back, sent]:
        if library == "pandas":
            assert_frame_equal(found, value)
        else:
            assert found.equals(value), found
assert "error" in _store.write(
    {"inside": frame},
    {"stored_as": "structured", "persist_mode": "auto", "image": None},
    target,
)

# Exported, with what an index says as a column.
for value in [frame, table]:
    shown = _table(value)
    for format in ["csv", "tsv", "json", "ndjson", "parquet", "arrow"]:
        # CSV holds no lists, as with Polars.
        if value is frame or format not in ("csv", "tsv"):
            assert shown.file(format), format
assert _table(frame).file("csv").startswith(b"id,n,s")

# A selected row is found again.
shown = _table(frame)
picked = shown.pick({"column": 0, "descending": True}, 0, ["id", "n"])
assert json.loads(json.dumps(picked)) == {"row": 1, "values": ["y", None]}
assert shown.find_row([("id", "y"), ("n", None)]) == 1
assert _table(pd.DataFrame([[1, 2]], columns=["a", "a"])).file("parquet")

# What Plexure makes itself, of the library an input asks for.
history = {
    "columns": [{"name": "f", "dtype": "Float64"}, {"name": "s", "dtype": "String"}],
    "values": [["inf"], ["a"]],
}
for library in ["pandas", "pyarrow"]:
    made = _query_frame(history, library)
    assert _frames.library_of(made) == library
"""


def test_they_are_stored_sent_and_exported():
    requirements()
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    subprocess.run([sys.executable, "-c", PARTS], check=True, env=env)


SHAPES = """
import dataclasses
import pandas as pd
import plexure

N = plexure.Parameter[int]("n")

@plexure.metadata(keys=[N], many=True)
@dataclasses.dataclass
class Box:
    area: plexure.Rectangle

try:
    @plexure.node()
    @plexure.bind(boxes=plexure.query(Box, all=True))
    def count(boxes: pd.DataFrame) -> int:
        return len(boxes)
except TypeError as error:
    assert "only be a polars.DataFrame" in str(error), error
else:
    raise AssertionError("not refused")
"""


def test_shapes_are_only_for_polars():
    require("pandas")
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    subprocess.run([sys.executable, "-c", SHAPES], check=True, env=env)
