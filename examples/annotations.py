"""Annotations: draw rectangles, points and polygons on images and use them in
nodes. They are kept in the database, by frame.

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
    annotations,
    bind,
    image,
    node,
)

framenr = Parameter[int]("framenr", min=0, max=9, step=1, default=0)
brightness = Parameter[int]("brightness", min=0, max=120, step=20, default=40)


class Quality(enum.Enum):
    GOOD = 1
    BLURRY = 2
    WRONG = 3


# A model of your own: one shape, and fields which get widgets.
@dataclasses.dataclass
class Review:
    where: Rectangle
    quality: Quality = Quality.GOOD
    certain: bool = True
    comment: str = ""


# Kept by frame only: changing the brightness shows the same rectangles.
@node()
@image("HxW", annotate=[Rectangle, Point, Polygon, Review], annotation_key=[framenr])
@bind(framenr=framenr, brightness=brightness)
def frame(framenr: int, brightness: int) -> np.ndarray:
    "A square which moves with the frame: draw around it, or click on it"
    pixels = np.full((120, 200), brightness, np.uint8)
    left = 10 + 18 * framenr
    pixels[40:70, left : left + 24] = 230
    return pixels


@node()
@bind(rectangles=annotations(frame, Rectangle))
def count(rectangles: list[Rectangle]) -> int:
    "How many rectangles the current frame has"
    return len(rectangles)


@node()
@bind(rectangles=annotations(frame, Rectangle))
def areas(rectangles: pl.DataFrame) -> pl.DataFrame:
    "Those of the current frame as a data frame"
    return rectangles.with_columns(area=pl.col("w") * pl.col("h"))


@node()
@bind(points=annotations(frame, Point), polygons=annotations(frame, Polygon))
def inside(points: list[Point], polygons: list[Polygon]) -> list:
    "Which points are within which polygons"

    def contains(polygon: Polygon, point: Point) -> bool:
        edges = zip(polygon.points, polygon.points[1:] + polygon.points[:1])
        return (
            sum(
                (y0 > point.y) != (y1 > point.y)
                and point.x < x0 + (point.y - y0) / (y1 - y0) * (x1 - x0)
                for (x0, y0), (x1, y1) in edges
            )
            % 2
            == 1
        )

    return [[contains(polygon, point) for polygon in polygons] for point in points]


@node()
@bind(reviews=annotations(frame, Review))
def to_check(reviews: list[Review]) -> list[str]:
    "The comments of what is not good"
    return [r.comment for r in reviews if r.quality is not Quality.GOOD]


@node()
@bind(rectangles=annotations(frame, Rectangle, all=True))
def per_frame(rectangles: pl.DataFrame) -> pl.DataFrame:
    "Of all frames, for instance to export them"
    return rectangles.group_by("framenr").len().sort("framenr")


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
