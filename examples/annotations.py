"""Annotations: draw rectangles on images and use them in nodes. They are kept in
the database, by frame.

Run `python examples/annotations.py` to open it in the native UI, or
`python examples/annotations.py --web` to serve it in the web UI.
"""

import sys

import numpy as np
import polars as pl

import plexure
from plexure import Parameter, Rectangle, annotations, bind, image, node

framenr = Parameter[int]("framenr", min=0, max=9, step=1, default=0)
brightness = Parameter[int]("brightness", min=0, max=120, step=20, default=40)


# Kept by frame only: changing the brightness shows the same rectangles.
@node()
@image("HxW", annotate=Rectangle, annotation_key=[framenr])
@bind(framenr=framenr, brightness=brightness)
def frame(framenr: int, brightness: int) -> np.ndarray:
    "A square which moves with the frame: draw a rectangle around it"
    pixels = np.full((120, 200), brightness, np.uint8)
    left = 10 + 18 * framenr
    pixels[40:70, left : left + 24] = 230
    return pixels


@node()
@bind(rectangles=annotations(frame))
def count(rectangles: list[Rectangle]) -> int:
    "How many rectangles the current frame has"
    return len(rectangles)


@node()
@bind(rectangles=annotations(frame))
def areas(rectangles: pl.DataFrame) -> pl.DataFrame:
    "Those of the current frame as a data frame"
    return rectangles.with_columns(area=pl.col("w") * pl.col("h"))


@node()
@bind(rectangles=annotations(frame, all=True))
def per_frame(rectangles: pl.DataFrame) -> pl.DataFrame:
    "Of all frames, for instance to export them"
    return rectangles.group_by("framenr").len().sort("framenr")


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
