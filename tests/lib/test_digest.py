"""Digests of the results of nodes tracked by value."""

import enum
import io
import math
from pathlib import Path

import numpy as np
import pandas as pd
import polars as pl
import pyarrow as pa
import pydantic
import pytest
from PIL import Image

from plexure import _digest, _frames, _store


class Color(enum.Enum):
    RED = 1
    BLUE = 2


class Model(pydantic.BaseModel):
    name: str
    data: list[float]


def of(value) -> str:
    said = _digest.digest(value)
    assert "of" in said, said
    return said["of"]


FRAME = {"a": [1, 2, None], "s": ["x", None, "y"], "f": [0.1, 0.2, 0.3]}


def values() -> list:
    """Of which no two are the same."""
    return [
        None,
        True,
        1,
        1.0,
        -1,
        2**70,
        0.0,
        -0.0,
        math.nan,
        math.inf,
        0.1 + 0.2,
        0.3,
        "1",
        "",
        "\ud800",
        Path("1"),
        Color.RED,
        Color.BLUE,
        [],
        (),
        {},
        [1, 2],
        (1, 2),
        [2, 1],
        [1.0, 2],
        {"a": 1, "b": 2},
        {"b": 2, "a": 1},
        {1: "a"},
        {"1": "a"},
        Model(name="x", data=[1.0]),
        Model(name="x", data=[1.5]),
        np.float64(1.0),
        np.arange(6),
        np.arange(6).reshape(2, 3),
        np.arange(6).reshape(3, 2),
        np.arange(6, dtype="float64"),
        np.arange(6, dtype="int32"),
        np.arange(6, dtype=">i4"),
        np.zeros((0, 3)),
        np.zeros((3, 0)),
        np.array(1),
        np.array(["2020-01-01"], dtype="datetime64[D]"),
        np.array(["2020-01-01"], dtype="datetime64[ns]"),
        np.zeros(2, dtype=[("a", "i4"), ("b", "i4")]),
        np.zeros(2, dtype=[("a", "i4"), ("c", "i4")]),
        [np.arange(6)],
        {"image": Image.new("L", (2, 3))},
        Image.new("L", (2, 3)),
        Image.new("L", (3, 2)),
        Image.new("RGB", (2, 3)),
        Image.new("RGB", (2, 3), "red"),
        Image.new("P", (2, 3)),
        pl.DataFrame(FRAME),
        pl.DataFrame(FRAME).rename({"a": "b"}),
        pl.DataFrame(FRAME).select("s", "a", "f"),
        pl.DataFrame(FRAME).reverse(),
        pl.DataFrame(FRAME).cast({"a": pl.Int32}),
        pl.DataFrame(),
        [pl.DataFrame(FRAME)],
        pd.DataFrame(FRAME),
        pd.DataFrame(FRAME, index=[3, 4, 5]),
        pa.table(FRAME),
    ]


def test_values_which_differ_have_different_digests():
    found = {}
    for value in values():
        digest = of(value)
        assert digest not in found, (value, found[digest])
        found[digest] = value


def test_the_digest_is_of_the_value_only():
    for one, other in zip(values(), values(), strict=True):
        assert of(one) == of(other), one


def test_the_layout_in_memory_does_not_count():
    array = np.arange(12.0).reshape(3, 4)
    assert of(array) == of(np.asfortranarray(array)) == of(array[::-1][::-1])
    assert of(array[:, ::2]) == of(array[:, ::2].copy())
    frame = pl.DataFrame({"a": range(1000), "s": [str(i % 7) for i in range(1000)]})
    parts = pl.concat([frame[:300], frame[300:]], rechunk=False)
    assert parts.n_chunks() == 2
    assert of(frame) == of(parts) == of(frame.filter(pl.col("a") >= 0))
    assert of(frame) == of(frame.with_columns(pl.col("a").set_sorted()))
    # What is under a missing value.
    masked = pl.DataFrame({"a": [1, 2]}).with_columns(
        pl.when(pl.col("a") > 1).then("a").alias("a")
    )
    assert of(masked) == of(pl.DataFrame({"a": [None, 2]}))


STORED = [
    ("structured", {"a": [1, 2.5, (None, b"x")], "c": Color.RED, 3: np.float32(1.5)}),
    ("structured", Model(name="x", data=[1.0, math.inf])),
    (
        "structured",
        {"t": pl.DataFrame(FRAME), "a": np.eye(3), "i": Image.new("L", (2, 3))},
    ),
    ("array", np.arange(6, dtype=">f4").reshape(2, 3)),
    ("array", np.asfortranarray(np.eye(3))),
    ("array", np.array(1.5)),
    ("picture", Image.new("RGBA", (4, 5), "red")),
    ("picture", Image.new("RGB", (4, 5), "red").quantize()),
    ("picture", Image.new("1", (9, 5), 1)),
    ("frame", pl.DataFrame({**FRAME, "l": [[1, None], None, []]})),
    ("frame", pl.DataFrame(FRAME).cast({"s": pl.Categorical})),
    ("frame", pd.DataFrame(FRAME, index=[3, 4, 5])),
    ("frame", pa.table(FRAME)),
]


@pytest.mark.parametrize("mode", ["auto", "inline", "compress"])
@pytest.mark.parametrize(("kind", "value"), STORED)
def test_what_is_read_back_has_the_digest_it_had(tmp_path, kind, value, mode):
    library = _frames.library_of(value) or _frames.POLARS
    node = {"stored_as": kind, "persist_mode": mode, "image": None, "library": library}
    written = _store.write(value, node, {"data": str(tmp_path), "folder": "f"})
    assert "error" not in written, written
    back = _store.read(written, node, str(tmp_path))
    assert of(back) == of(value)


def test_what_was_made_of_an_image_array_has_the_digest_it_had(tmp_path):
    spec = {
        "dims": "CxHxW",
        "batch": None,
        "channel": 0,
        "height": 1,
        "width": 2,
        "channels": 3,
    }
    node = {
        "stored_as": "array",
        "persist_mode": "auto",
        "image": spec,
        "library": "polars",
    }
    value = np.random.default_rng(0).random((3, 4, 5)).astype("float32")
    written = _store.write(value, node, {"data": str(tmp_path), "folder": "f"})
    assert written["file"].endswith(".tiff")
    assert of(_store.read(written, node, str(tmp_path))) == of(value)


@pytest.mark.parametrize(
    "value",
    [object(), [io.BytesIO()], np.array([object()]), pd.DataFrame({"a": [1, "x"]})],
)
def test_what_cannot_be_compared_says_why(value):
    said = _digest.digest(value)
    assert list(said) == ["none"]
    assert said["none"]
