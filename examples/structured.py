"""Structured node outputs, shown as a tree.

Run `python examples/structured.py` to open it in the native UI, or
`python examples/structured.py --web` to serve it in the web UI.
"""

import dataclasses
import sys
from typing import NamedTuple

# numpy before polars: importing them the other way round crashes with nixpkgs.
import numpy as np
import polars as pl
from pydantic import BaseModel, computed_field

import plexure
from plexure import bind, image, node


class Statistics(NamedTuple):
    mean: float
    maximum: float


@node()
def samples(count: int = 1000) -> list:
    "A long list: shown a hundred items at a time"
    return [i % 17 for i in range(count)]


@node()
@bind(values=samples)
def statistics(values: list) -> Statistics:
    "A named tuple: shown with its field names"
    return Statistics(sum(values) / len(values), max(values))


@node()
@bind(values=samples, stats=statistics)
def report(values: list, stats: Statistics) -> dict:
    "Dicts, lists and tuples nest, and can hold data frames"
    frame = pl.DataFrame({"value": values})
    return {
        "statistics": stats,
        "size": (len(values), 1),
        "frame": frame,
        "most common": frame["value"].value_counts(sort=True).head(3).to_dicts(),
    }


@dataclasses.dataclass
class Extremes:
    lowest: int
    highest: int
    values: list[int]


@node()
@bind(values=samples)
def extremes(values: list) -> Extremes:
    "Dataclasses are shown field by field"
    return Extremes(min(values), max(values), sorted(set(values)))


class Bucket(BaseModel):
    low: int
    count: int


class Histogram(BaseModel):
    width: int
    buckets: list[Bucket]

    @computed_field
    @property
    def total(self) -> int:
        return sum(bucket.count for bucket in self.buckets)


@node()
@bind(values=samples)
def histogram(values: list, width: int = 4) -> Histogram:
    "Pydantic models are shown field by field, computed fields included"
    counts = {}
    for value in values:
        low = value - value % width
        counts[low] = counts.get(low, 0) + 1
    buckets = [Bucket(low=low, count=n) for low, n in sorted(counts.items())]
    return Histogram(width=width, buckets=buckets)


@node()
@image(dims="HxW")
def masks(size: int = 64) -> dict:
    "`image` applies to the arrays inside a structure"
    y, x = np.mgrid[0:size, 0:size]
    centre = (size - 1) / 2
    return {
        "disc": ((x - centre) ** 2 + (y - centre) ** 2 < (size / 3) ** 2),
        "checkerboard": (x // 8 + y // 8) % 2 == 0,
    }


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
