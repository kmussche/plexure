"""Overlays: rectangles drawn on images, carried by the image or computed by
other nodes.

Run `python examples/overlays.py` to open it in the native UI, or
`python examples/overlays.py --web` to serve it in the web UI.
"""

import sys

import numpy as np

import plexure
from plexure import Image, Parameter, Rectangle, bind, image, node

SIZE = 200

count = Parameter[int]("count", min=0, max=6, step=1, default=3)


def squares(count: int) -> list[Rectangle]:
    "Where the bright squares of the picture are"
    return [Rectangle(20 + 28 * i, 20 + 25 * i, 24, 24) for i in range(count)]


@node()
@bind(count=count)
def detections(count: int) -> list[Rectangle]:
    "Boxes a model might have found, drawn on both images"
    return [
        Rectangle(r.x - 3, r.y - 3, r.w + 6, r.h + 6, label=f"square {i}")
        for i, r in enumerate(squares(count))
    ]


@node()
@image("HxW", overlay=detections)
@bind(count=count)
def picture(count: int) -> np.ndarray:
    "Its overlay is computed by another node, without computing it again"
    pixels = np.full((SIZE, SIZE), 40, np.uint8)
    for r in squares(count):
        pixels[int(r.y) : int(r.y + r.h), int(r.x) : int(r.x + r.w)] = 220
    return pixels


@node()
@image("HxW", overlay=[detections])
@bind(pixels=picture)
def inverted(pixels: np.ndarray) -> Image:
    "An image can also carry overlays of its own"
    result = Image.from_numpy(255 - pixels)
    result.overlays.append(
        Rectangle(0, 0, SIZE / 2, 16, label="inverted", color="#40a0ff")
    )
    return result


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
