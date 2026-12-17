"""Writing and reading the results of ``persist`` nodes (``plexure._store``)."""

import importlib.util
import os
import subprocess
import sys
from pathlib import Path

import pytest

import plexure

# What the scripts below start with. They run in processes of their own: numpy
# must be imported before polars, which other tests may have imported here (see
# test_worker.py).
PRELUDE = """
import enum, json, math, sys, typing
from collections import OrderedDict, defaultdict
from pathlib import Path

import numpy as np
import polars as pl
import PIL.Image
import pydantic
from polars.testing import assert_frame_equal
from plexure import _store

DATA = Path(sys.argv[1])
TARGET = {"data": str(DATA), "folder": "node@1-0"}


def about(stored_as, persist_mode="auto", image=None):
    return {"stored_as": stored_as, "persist_mode": persist_mode, "image": image}


def files():
    return sorted(
        p.relative_to(DATA).as_posix() for p in DATA.rglob("*") if p.is_file()
    )


def store(value, node):
    written = _store.write(value, node, TARGET)
    assert "error" not in written, written
    assert not [f for f in files() if f.endswith(".tmp")], files()
    return written


def round_trip(value, node):
    written = store(value, node)
    return written, _store.read(written, node, str(DATA))


def refused(value, node, why):
    before = files()
    written = _store.write(value, node, TARGET)
    assert list(written) == ["error"] and why in written["error"], written
    assert files() == before
"""


@pytest.fixture
def check(tmp_path):
    """Runs a script against an empty data storage."""
    for module in ("numpy", "polars", "tifffile", "PIL", "pydantic"):
        if importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")

    def check(script):
        env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
        command = [sys.executable, "-c", PRELUDE + script, str(tmp_path / "data")]
        done = subprocess.run(
            command, env=env, capture_output=True, text=True, check=False
        )
        assert done.returncode == 0, done.stderr

    return check


ARRAYS = """
def same(a, b):
    assert type(b) is np.ndarray and b.dtype == a.dtype and b.shape == a.shape, (a, b)
    np.testing.assert_array_equal(a, b)


rng = np.random.default_rng(0)
arrays = [
    np.array(1.5),
    np.arange(12).reshape(3, 4),
    np.asfortranarray(np.arange(6.0).reshape(2, 3)),
    np.zeros((0, 3), dtype="int8"),
    np.array([np.nan, np.inf, -0.0]),
    np.array([1, 2], dtype=">u4"),
    np.array(["a", "bé"]),
    np.array([(1, 2.0)], dtype=[("a", "i4"), ("b", "f8")]),
    np.array(["2020-01-01"], dtype="datetime64[D]"),
    np.array([1 + 2j]),
]
for mode, extension in [("auto", "npy"), ("file", "npy"), ("compress", "npz")]:
    for array in arrays:
        written, back = round_trip(array, about("array", mode))
        assert written["file"].startswith("node@1-0/"), written
        assert written["file"].endswith("." + extension), written
        same(array, back)
for array in arrays:
    written, back = round_trip(array, about("array", "inline"))
    assert list(written) == ["npy"], written
    same(array, back)

_store.MAX_INLINE = 100
written, back = round_trip(np.arange(100), about("array", "inline"))
assert written["file"].endswith(".npy"), written
same(np.arange(100), back)

refused(np.array([object()]), about("array"), "array of objects")
refused(np.ma.masked_array([1, 2]), about("array"), "MaskedArray")
refused([1, 2], about("array"), "not a numpy array")
"""


def test_arrays(check):
    check(ARRAYS)


IMAGES = """
from plexure import _plexure, node, image, graph


def spec(dims):
    def f() -> int:
        return 0

    f.__name__ = f"f{len(graph()['nodes'])}"
    node()(image(dims=dims)(f))
    return graph()["nodes"][-1]["image"]


rng = np.random.default_rng(0)
shapes = {
    "HxW": (5, 7),
    "WxH": (7, 5),
    "HxWx1": (5, 7, 1),
    "HxWx3": (5, 3, 3),
    "HxWx4": (4, 4, 4),
    "3xHxW": (3, 5, 7),
    "BxHxW": (3, 4, 5),
    "BxHxWx3": (2, 5, 7, 3),
    "Bx1xHxW": (4, 1, 3, 3),
    "Bx4xHxW": (1, 4, 3, 2),
}
dtypes = ["bool", "uint8", "int8", "uint16", "int32", "int64", "uint64",
          "float16", "float32", "float64", ">u2", ">f4"]
for dims, shape in shapes.items():
    for dtype in dtypes:
        for mode in ["auto", "compress"]:
            array = (rng.random(shape) * 100)
            array = (array > 50 if dtype == "bool" else array).astype(dtype)
            written, back = round_trip(array, about("array", mode, spec(dims)))
            assert written["file"].endswith(".tiff"), (dims, dtype, written)
            assert back.dtype == array.dtype and back.shape == array.shape, (dims, dtype)
            np.testing.assert_array_equal(array, back, err_msg=f"{dims} {dtype}")

# Other tools see height, width and channels, and a page per image.
import tifffile

array = np.zeros((2, 3, 5, 7), dtype="uint8")
written, _ = round_trip(array, about("array", image=spec("Bx3xHxW")))
with tifffile.TiffFile(DATA / written["file"]) as file:
    assert [page.shape for page in file.pages] == [(5, 7, 3)] * 2

# What is not an image it can be is an array like any other.
for array in [np.zeros((2, 2, 2)), np.zeros((0, 3)), np.array([[1j]])]:
    written, back = round_trip(array, about("array", image=spec("HxW")))
    assert written["file"].endswith(".npy"), written
    np.testing.assert_array_equal(array, back)
"""


def test_image_arrays(check):
    check(IMAGES)


PICTURES = """
rng = np.random.default_rng(0)


def made(mode):
    size = (9, 5)
    if mode in ("P", "PA"):
        noise = PIL.Image.frombytes("RGB", size, rng.bytes(9 * 5 * 3))
        image = noise.convert("P", palette=PIL.Image.Palette.ADAPTIVE, colors=7)
        return image.convert("PA") if mode == "PA" else image
    if mode == "F":
        return PIL.Image.fromarray(rng.random((5, 9)).astype("float32"))
    blank = PIL.Image.new(mode, size)
    return PIL.Image.frombytes(mode, size, rng.bytes(len(blank.tobytes())))


def same(a, b):
    assert (a.mode, a.size) == (b.mode, b.size), (a, b)
    assert a.tobytes() == b.tobytes(), a.mode
    assert a.info.get("transparency") == b.info.get("transparency"), a.mode
    if a.mode in ("P", "PA"):
        assert a.palette.mode == b.palette.mode
        assert a.getpalette(a.palette.mode) == b.getpalette(b.palette.mode)


for compress in ["auto", "compress"]:
    node = about("picture", compress)
    for mode in sorted(_store.PICTURE_MODES):
        image = made(mode)
        written, back = round_trip(image, node)
        assert written["file"].endswith(".tiff"), written
        assert type(back) is PIL.Image.Image
        same(image, back)

    for mode, transparency in [
        ("P", 3), ("P", bytes(range(7))), ("L", 7), ("RGB", (1, 2, 3)),
    ]:
        image = made(mode)
        image.info["transparency"] = transparency
        same(image, round_trip(image, node)[1])

    # Palettes with alpha.
    image = made("P")
    image.putpalette(bytes(range(40)), "RGBA")
    same(image, round_trip(image, node)[1])

# What was in the file it came from does not change how it is written.
jpeg = DATA.parent / "a.tiff"
made("RGB").save(jpeg, compression="jpeg")
opened = PIL.Image.open(jpeg)
opened.load()
same(PIL.Image.frombytes("RGB", opened.size, opened.tobytes()),
     round_trip(opened, about("picture"))[1])

# Larger than what Pillow opens without complaint.
PIL.Image.MAX_IMAGE_PIXELS = 10
large = made("L")
same(large, round_trip(large, about("picture"))[1])

for mode in ["RGBX", "YCbCr", "HSV"]:
    refused(PIL.Image.new(mode, (2, 2)), about("picture"), f"mode {mode}")
refused(np.zeros((2, 2)), about("picture"), "not a PIL image")
"""


def test_pil_images(check):
    check(PICTURES)


FRAMES = """
import datetime, decimal

frame = pl.DataFrame(
    {
        "int": [1, None],
        "float": [float("nan"), -0.0],
        "text": ["é", None],
        "bool": [True, False],
        "date": [datetime.date(2020, 1, 1), None],
        "when": [datetime.datetime(2020, 1, 1, 12), None],
        "span": [datetime.timedelta(1), None],
        "bytes": [b"a", None],
        "list": [[1], []],
        "struct": [{"a": 1}, {"a": None}],
        "decimal": [decimal.Decimal("1.50"), None],
        "null": [None, None],
    }
).with_columns(
    pl.col("text").cast(pl.Categorical).alias("category"),
    pl.col("text").cast(pl.Enum(["é", "f"])).alias("enum"),
    pl.Series("array", [[1, 2], [3, 4]], dtype=pl.Array(pl.UInt8, 2)),
    pl.col("when").dt.replace_time_zone("Europe/Amsterdam").alias("zoned"),
)
for value in [frame, frame.clear(), pl.DataFrame()]:
    for mode in ["auto", "file"]:
        written, back = round_trip(value, about("frame", mode))
        assert written["file"].endswith(".parquet"), written
        assert back.schema == value.schema, back.schema
        assert_frame_equal(back, value)

objects = pl.DataFrame({"a": pl.Series([object()], dtype=pl.Object)})
refused(objects, about("frame"), "Error")
refused(frame.lazy(), about("frame"), "not a Polars data frame")
"""


def test_data_frames(check):
    check(FRAMES)


STRUCTURED = """
class Colour(enum.Enum):
    RED = 1


class Mode(enum.Flag):
    R = 1
    W = 2


class Name(enum.StrEnum):
    A = "a"


class Point(typing.NamedTuple):
    x: int
    y: float = 0.0


class Inner(pydantic.BaseModel):
    when: tuple[int, int] = (1, 2)


class Model(pydantic.BaseModel):
    model_config = pydantic.ConfigDict(extra="allow")
    name: str = pydantic.Field(alias="NAME")
    inner: Inner = Inner()
    count: int = 0

    @pydantic.computed_field
    @property
    def double(self) -> int:
        return 2 * self.count


def same(a, b):
    assert type(a) is type(b), (a, b)
    if isinstance(a, np.ndarray):
        assert a.dtype == b.dtype
        np.testing.assert_array_equal(a, b)
    elif isinstance(a, pl.DataFrame):
        assert_frame_equal(a, b)
    elif isinstance(a, PIL.Image.Image):
        assert (a.mode, a.tobytes()) == (b.mode, b.tobytes())
    elif isinstance(a, dict):
        assert len(a) == len(b)
        for (k, v), (key, value) in zip(a.items(), b.items()):
            same(k, key)
            same(v, value)
    elif isinstance(a, (list, tuple)):
        assert len(a) == len(b)
        for x, y in zip(a, b):
            same(x, y)
    elif isinstance(a, float):
        assert str(a) == str(b)
    elif isinstance(a, pydantic.BaseModel):
        same(dict(a), dict(b))
        assert a.model_fields_set == b.model_fields_set
    else:
        assert a == b, (a, b)


shared = [1]
plain = {"a": [1, 2.0, True, None, "é"], "b": {}}
values = [
    plain,
    [],
    (1, (2,), ()),
    [float("nan"), float("inf"), -float("inf"), -0.0, 1e300],
    [2**63, -(2**63), 10**400, 5],
    [b"", b"\\x00\\xff"],
    {1: "a", (2, 3): None, True: 1.5},
    {"$plexure": "array", "file": "../../x"},
    [Colour.RED, Mode.R | Mode.W, Mode(0), Name.A, {Colour.RED: Name.A}],
    [Point(1, 2.5), Model(NAME="n", extra_one=(1,)), Inner(when=(3, 4))],
    [np.float32(1.5), np.int64(3), np.float64(2.0), np.bool_(True), np.str_("x")],
    [shared, shared],
]
for value in values:
    for mode in ["auto", "file", "compress"]:
        written, back = round_trip(value, about("structured", mode))
        assert written["file"].endswith(".json"), written
        same(value, back)
    written, back = round_trip(value, about("structured", "inline"))
    assert list(written) == ["json"], written
    same(value, back)

# Plain values are plain JSON.
written = store(plain, about("structured", "inline"))
assert json.loads(written["json"]) == plain

# Arrays, frames and images are files of their own.
rich = {
    "weights": np.arange(3),
    "table": [pl.DataFrame({"a": [1]})],
    "picture": PIL.Image.new("RGB", (2, 2), (1, 2, 3)),
    "gray": np.zeros((2, 3), dtype="uint16"),
}
spec = {"dims": "HxW", "height": 0, "width": 1, "batch": None, "channel": None,
        "channels": 1, "vmin": None, "vmax": None}
for mode, arrays in [("file", "npy"), ("compress", "npz"), ("inline", "npy")]:
    node = about("structured", mode)
    before = set(files())
    written, back = round_trip(rich, node)
    same(rich, back)
    new = sorted(set(files()) - before)
    names = sorted(Path(f).name for f in new)
    expected = ["0." + arrays, "1.parquet", "2.tiff", "3." + arrays]
    assert names == expected + ([] if mode == "inline" else ["value.json"]), names
    assert len({Path(f).parent for f in new}) == 1
    # With ``@image``, arrays which fit are images.
    written, back = round_trip(rich, about("structured", mode, spec))
    same(rich, back)
    assert any(f.endswith("3.tiff") for f in set(files()) - before)

# The JSON in a file names files beside it, the one in the database from the data
# storage on.
written = store(rich, about("structured", "file"))
text = (DATA / written["file"]).read_text()
assert '"file": "0.npy"' in text and written["file"].endswith("/value.json")
written = store(rich, about("structured", "inline"))
assert '"file": "node@1-0/' in written["json"]

_store.MAX_INLINE = 10
for value in [plain, rich]:
    before = set(files())
    written, back = round_trip(value, about("structured", "inline"))
    assert "file" in written, written
    same(value, back)
    # Written once.
    assert len({Path(f).parts[1] for f in set(files()) - before}) == 1
_store.MAX_INLINE = 64 << 20

node = about("structured")
cycle = []
cycle.append(cycle)
refused(cycle, node, "contains itself")
deep = []
for _ in range(200):
    deep = [deep]
refused(deep, node, "nested too deeply")
deep = ()
for _ in range(80):
    deep = (deep,)
refused(deep, node, "nested too deeply")
for value, why in [
    ([{1, 2}], "type set"),
    ([object()], "type object"),
    (OrderedDict(), "type collections.OrderedDict"),
    (defaultdict(list), "type collections.defaultdict"),
    ([1j], "type complex"),
    (["\\udc80"], "surrogates"),
    ([np.array([object()])], "array of objects"),
]:
    # With something to write before it.
    refused([np.arange(2), value], node, why)


def local():
    class Local(enum.Enum):
        A = 1

    return Local.A


refused([local()], node, "cannot be found again")


class Private(pydantic.BaseModel):
    _hidden: int = 1


refused([Private()], node, "private attributes")

# Classes which changed or are gone.
node = about("structured", "inline")
point = store([Point(1)], node)
model = store([Inner()], node)
colour = store([Colour.RED], node)


class Inner(pydantic.BaseModel):
    other: int = 1


del Colour
Point = dict
for written in [point, model, colour]:
    try:
        _store.read(written, node, str(DATA))
    except Exception:
        pass
    else:
        raise AssertionError(written)

# Nothing is imported.
assert "antigravity" not in sys.modules
evil = {"json": '{"$plexure": "enum", "class": ["antigravity", "X"], "v": 1}'}
try:
    _store.read(evil, node, str(DATA))
except LookupError:
    pass
assert "antigravity" not in sys.modules
"""


def test_structured_values(check):
    check(STRUCTURED)
