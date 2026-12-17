"""Keeping results across restarts: data frames, arrays, images and structured
data in a database and its data storage. (``caching.py`` shows the difference
with computing and with the memory cache.)

Run `python examples/persistence.py` to open it in the native UI, or
`python examples/persistence.py --web` to serve it in the web UI. Then:

1. Wait for all results: each node takes a moment.
2. "⟳ Reload", or close Plexure and start it again: they are there at once.
3. Change `count`, and then back: the old results are there at once again.
4. Change the `version` of a node in this file and reload: its results are stored
   anew. "View" > "Database" lists the tables, also that of the old version, which
   it can delete with its files (or `plexure database drop TABLE`). `total` has
   `version="auto"`: change its code instead. The table has the rows of both
   versions, and "Outdated" (or `plexure database prune TABLE`) deletes the old ones.
5. "🔁 Job…" in the "…" menu of `measurements`: give `count` the values
   `100, 1000, 10000` and start. They are computed in the background, and the
   database has them when `count` is set to one of them (or `plexure job
   measurements count=100,1000,10000`). Ticked "Automatic", the job is saved
   with the file (in its database) and fills the database again after a version changed.

Hovering ℹ in the output table says whether a result was computed or came from
the database, and where that and the files are. 🔄 computes a node again, and 🗑
removes what is stored of it, files included.

It needs numpy, Polars, Pillow, tifffile and pydantic.
"""

import sys
import time

# numpy before polars: importing them the other way round crashes with nixpkgs.
import numpy as np
import PIL.Image
import polars as pl
from pydantic import BaseModel, ConfigDict

import plexure
from plexure import Parameter, bind, image, node

# How long each pretend computation takes.
SECONDS = 1

# The database needs explicit parameters to have a name.
count = Parameter[int]("count")


def work() -> None:
    time.sleep(SECONDS)


# Change the version of a node whenever it would return something else for the
# same parameters, or say version="auto" to have that done when its code changes.


@node(persist=True, version="1")
@bind(count=count)
def measurements(count: int = 1000) -> pl.DataFrame:
    "A data frame: kept in a Parquet file"
    work()
    random = np.random.default_rng(0)
    return pl.DataFrame(
        {
            "time": np.linspace(0, 10, count),
            "value": random.normal(size=count).cumsum(),
        }
    )


@node(persist=True, version="1")
@bind(table=measurements)
def smoothed(table: pl.DataFrame) -> np.ndarray:
    "An array: kept in an NPY file"
    work()
    values = table["value"].to_numpy()
    return np.convolve(values, np.ones(25) / 25, mode="same")


@node(persist="compress", version="1")
@bind(count=count)
@image(dims="BxHxW", vmin=-1, vmax=1)
def rings(count: int = 1000) -> np.ndarray:
    "A batch of images: kept in a compressed TIFF file, one page each"
    work()
    y, x = np.mgrid[-1:1:128j, -1:1:128j]
    radius = np.hypot(x, y)
    frequencies = np.array([1, 2, 4]) * count / 100
    return np.sin(frequencies[:, None, None] * radius).astype("float32")


@node(persist=True, version="1")
@bind(values=smoothed)
def chart(values: np.ndarray) -> PIL.Image.Image:
    "A PIL image: kept in a TIFF file"
    work()
    height = 120
    columns = np.array_split(values, min(400, len(values)))
    means = np.array([column.mean() for column in columns])
    span = np.ptp(means) or 1
    rows = ((means.max() - means) / span * (height - 1)).astype(int)
    pixels = np.full((height, len(means), 3), 255, dtype="uint8")
    pixels[rows, np.arange(len(means))] = (30, 90, 200)
    return PIL.Image.fromarray(pixels)


class Report(BaseModel):
    model_config = ConfigDict(arbitrary_types_allowed=True)

    count: int
    range: tuple[float, float]
    histogram: np.ndarray
    extremes: pl.DataFrame


@node(persist=True, version="1")
@bind(table=measurements, values=smoothed)
def report(table: pl.DataFrame, values: np.ndarray) -> Report:
    """Structured data: a JSON file, with the array and data frame in it in files
    of their own beside it"""
    work()
    return Report(
        count=table.height,
        range=(float(values.min()), float(values.max())),
        histogram=np.histogram(values, bins=10)[0],
        extremes=table.sort("value")[[0, -1]],
    )


@node(persist="inline", version="1")
@bind(found=report)
def summary(found: Report) -> dict:
    "Small structured data: kept in the database itself"
    work()
    low, high = found.range
    return {"points": found.count, "spread": high - low, "range": found.range}


@node(persist=True, version="auto")
@bind(count=count)
def total(count: int = 1000) -> int:
    "A version which follows the code"
    work()
    return sum(range(count))


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
