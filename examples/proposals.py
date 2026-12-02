"""Proposals and review: a node finds objects in pictures, and the user takes over
what is right, corrects it, and adds what was missed. Only what the user saved is
used, here to make a training set for an object detector.

The detector is a threshold and a flood fill of numpy and plain Python: what finds
the boxes is up to you, a neural network among it. What is plexure's is the rest:

- `detect` is an ordinary node. It gives the boxes as `Object`s, which `annotate`
  draws on the picture as orange proposals, leaving out those which are saved already.
  The tab lists them at the side: "Accept" makes a record of one (with the label of new
  ones above the image, and the fields of new ones), and "Accept all" of all; or draw
  your own, or drag a record to correct it.
- `Object` is a table of metadata kept by the frame, with a shape and a field. A
  record is not there for others before it is saved (💾 Save, or Ctrl+S in the image).
- `Review` has one record per frame, without a shape: reviewed or not, with a
  remark. A picture without objects is only one without any if it is reviewed.
- `training_set` only has the saved records of the frames which were reviewed.

Run `python examples/proposals.py` to open it in the native UI, or
`python examples/proposals.py --web` to serve it in the web UI.
"""

import dataclasses
import enum
import sys
from collections import deque

import numpy as np
import polars as pl

import plexure
from plexure import (
    Image,
    Parameter,
    Rectangle,
    bind,
    image,
    metadata,
    node,
    query,
)

HEIGHT, WIDTH = 100, 160

frame = Parameter[int]("frame", min=0, max=9, step=1, default=0)
threshold = Parameter[int]("threshold", min=60, max=250, step=10, default=140)
min_area = Parameter[int]("min_area", min=1, max=400, default=40)


class Kind(enum.Enum):
    PART = 1
    SCRAP = 2


@metadata(keys=[frame], many=True)
@dataclasses.dataclass
class Object:
    box: Rectangle
    kind: Kind = Kind.PART


@metadata(keys=[frame])
@dataclasses.dataclass
class Review:
    reviewed: bool = False
    remark: str = ""


@node(cache=True)
@bind(frame=frame)
def picture(frame: int) -> np.ndarray:
    "Bright blobs of different sizes in noise, which depend on the frame"
    rng = np.random.default_rng(frame)
    pixels = rng.integers(20, 90, (HEIGHT, WIDTH)).astype(np.uint8)
    for _ in range(int(rng.integers(2, 6))):
        h, w = rng.integers(8, 26, 2)
        y, x = rng.integers(0, HEIGHT - h), rng.integers(0, WIDTH - w)
        pixels[y : y + h, x : x + w] = rng.integers(160, 230)
    return pixels


def components(mask: np.ndarray) -> list[tuple[int, int, int, int, int]]:
    "The connected groups of True, as (left, top, width, height, area)"
    seen = np.zeros_like(mask)
    found = []
    for y, x in zip(*np.nonzero(mask)):
        if seen[y, x]:
            continue
        seen[y, x] = True
        queue = deque([(y, x)])
        top, left, bottom, right, area = y, x, y, x, 0
        while queue:
            cy, cx = queue.popleft()
            area += 1
            top, bottom = min(top, cy), max(bottom, cy)
            left, right = min(left, cx), max(right, cx)
            for ny, nx in ((cy - 1, cx), (cy + 1, cx), (cy, cx - 1), (cy, cx + 1)):
                inside = 0 <= ny < mask.shape[0] and 0 <= nx < mask.shape[1]
                if inside and mask[ny, nx] and not seen[ny, nx]:
                    seen[ny, nx] = True
                    queue.append((ny, nx))
        found.append((left, top, right - left + 1, bottom - top + 1, area))
    return found


@node(cache=True)
@bind(pixels=picture, level=threshold, smallest=min_area)
def detect(pixels: np.ndarray, level: int, smallest: int) -> list[Object]:
    "The automatic pre-annotation: what is brighter than the threshold"
    found = components(pixels > level)
    return [
        Object(Rectangle(x, y, w, h, color="#ffaa00"))
        for x, y, w, h, area in found
        if area >= smallest
    ]


def overlap(a: Rectangle, b: Rectangle) -> float:
    "Intersection over union"
    width = min(a.x + a.w, b.x + b.w) - max(a.x, b.x)
    height = min(a.y + a.h, b.y + b.h) - max(a.y, b.y)
    if width <= 0 or height <= 0:
        return 0.0
    both = width * height
    return both / (a.w * a.h + b.w * b.h - both)


@node()
@image("HxW", annotate=[Object, Review])
@bind(pixels=picture, proposals=detect, saved=query(Object))
def annotate(pixels: np.ndarray, proposals: list[Object], saved: list[Object]) -> Image:
    """The picture with the proposals which have no saved record yet. This node
    queries what it edits: it is computed again when something is saved."""
    result = Image.from_numpy(pixels)
    for proposal in proposals:
        if all(overlap(proposal.box, mine.box) < 0.5 for mine in saved):
            result.overlays.append(proposal.box)
    return result


@node()
@bind(objects=query(Object, all=True), reviews=query(Review, all=True))
def training_set(objects: pl.DataFrame, reviews: pl.DataFrame) -> pl.DataFrame:
    "The boxes of the frames which were reviewed, one row each, to train with"
    reviewed = reviews.filter(pl.col("reviewed")).select("frame")
    return (
        objects.join(reviewed, on="frame")
        .unnest("box")
        .select("frame", "x", "y", "w", "h", "kind")
    )


@node()
@bind(reviews=query(Review, all=True))
def review_status(reviews: pl.DataFrame) -> str:
    "How far the review is"
    done = reviews.filter(pl.col("reviewed")).height
    return f"{done} of 10 frames reviewed"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
