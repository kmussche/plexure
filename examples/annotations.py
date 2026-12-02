"""Metadata: what the user enters about images, kept in the database and used by
other nodes: rectangles, points and polygons drawn on them, records with fields of
their own, and one label for a whole image.

Changes are kept apart until the user saves them (💾 Save, or Ctrl+S in the image).

Run `python examples/annotations.py` to open it in the native UI, or
`python examples/annotations.py --web` to serve it in the web UI.
"""

import dataclasses
import enum
import sys

import numpy as np
import polars as pl

import plexure
from plexure import (
    Parameter,
    Point,
    Polygon,
    Rectangle,
    bind,
    image,
    metadata,
    node,
    query,
)

framenr = Parameter[int]("framenr", min=0, max=9, step=1, default=0)
brightness = Parameter[int]("brightness", min=0, max=120, step=20, default=40)


class Quality(enum.Enum):
    GOOD = 1
    BLURRY = 2
    WRONG = 3


# Kept by frame only: changing the brightness shows the same records. Each table
# is a class, and each of them can be edited in the same image.
@metadata(keys=[framenr], many=True)
@dataclasses.dataclass
class Box:
    where: Rectangle


@metadata(keys=[framenr], many=True)
@dataclasses.dataclass
class Spot:
    where: Point


@metadata(keys=[framenr], many=True)
@dataclasses.dataclass
class Area:
    where: Polygon


# A model with fields, which get widgets.
@metadata(keys=[framenr], many=True)
@dataclasses.dataclass
class Review:
    where: Rectangle
    quality: Quality = Quality.GOOD
    certain: bool = True
    comment: str = ""


# Without a shape it is about the whole image, and with `many=False` there is one.
@metadata(keys=[framenr])
@dataclasses.dataclass
class FrameLabel:
    quality: Quality = Quality.GOOD
    description: str = ""


@node()
@image("HxW", annotate=[Box, Spot, Area, Review, FrameLabel])
@bind(framenr=framenr, brightness=brightness)
def frame(framenr: int, brightness: int) -> np.ndarray:
    "A square which moves with the frame: draw around it, or click on it"
    pixels = np.full((120, 200), brightness, np.uint8)
    left = 10 + 18 * framenr
    pixels[40:70, left : left + 24] = 230
    return pixels


@node()
@bind(boxes=query(Box))
def count(boxes: list[Box]) -> int:
    "How many boxes the current frame has (those which are saved)"
    return len(boxes)


@node()
@bind(boxes=query(Box))
def areas(boxes: pl.DataFrame) -> pl.DataFrame:
    "Those of the current frame as a data frame: the shape is one column"
    where = pl.col("where").struct
    return boxes.with_columns(area=where.field("w") * where.field("h"))


@node()
@bind(spots=query(Spot), areas=query(Area))
def inside(spots: list[Spot], areas: list[Area]) -> list:
    "Which spots are within which areas"

    def contains(area: Polygon, spot: Point) -> bool:
        edges = zip(area.points, area.points[1:] + area.points[:1])
        return (
            sum(
                (y0 > spot.y) != (y1 > spot.y)
                and spot.x < x0 + (spot.y - y0) / (y1 - y0) * (x1 - x0)
                for (x0, y0), (x1, y1) in edges
            )
            % 2
            == 1
        )

    return [[contains(a.where, s.where) for a in areas] for s in spots]


@node()
@bind(reviews=query(Review))
def to_check(reviews: list[Review]) -> list[str]:
    "The comments of what is not good"
    return [r.comment for r in reviews if r.quality is not Quality.GOOD]


@node()
@bind(label=query(FrameLabel))
def verdict(label: FrameLabel | None) -> str:
    "What the frame is said to be, if anything is"
    if label is None:
        return "not labelled"
    return f"{label.quality.name.lower()}: {label.description}"


@node()
@bind(boxes=query(Box, all=True))
def per_frame(boxes: pl.DataFrame) -> pl.DataFrame:
    "Of all frames, for instance to export them"
    return boxes.group_by("framenr").len().sort("framenr")


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
