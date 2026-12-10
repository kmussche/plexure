"""Looking inside nodes: `plexure.display` shows values while a node computes.

Run `python examples/display.py` to open it in the native UI, or
`python examples/display.py --web` to serve it in the web UI. Then:

1. Open the "…" menu of `relax` and choose "Debug display". The node runs again, and
   Nodes (in Control) has a row for each value it displayed under it. Debug display is
   turned on in the scope Control shows and holds in it and below it: make a scope
   "tuning" below /Default, select it and turn it on there, and /Default keeps using its
   cache.
2. Press 🐞 in the "🐞 displays" row: the tab lists what `relax` displayed, by label.
   `error` shows how the loop developed (a label which is used again replaces the value of
   the label), `step 0`... keep what each step had, up to 25.
3. Change `steps` or `rate`: the tab is updated as the node runs again.
4. Turn it on for `picture` too: `plexure.display` shows an array as an image when the
   node has `@image` with as many axes, a data frame as a table, and the other array as
   a table as well.
5. `breaks` fails halfway; what it displayed up to then is there all the same. `breaks`
   is lazy, so open its value (🔍) to run it.
6. While debug display is on, the results of the node are not taken from the cache or the
   database, and not stored there: `relax` has `cache=True`, which its menu warns about.

It needs numpy and polars.
"""

import sys

import numpy as np
import polars as pl

import plexure
from plexure import image, node


@node(cache=True)
def relax(steps: int = 12, rate: float = 0.4) -> float:
    "Brings a value towards zero, step by step"
    value = 1.0
    for step in range(steps):
        value -= rate * value
        # The same label: only the latest is kept.
        plexure.display(value, "error")
        # A label of its own for each: the first 25 are kept.
        plexure.display({"step": step, "value": round(value, 4)}, f"step {step}")
    return value


@node()
@image(dims="HxWx3")
def picture(size: int = 32) -> np.ndarray:
    "An array with the axes of its `@image` is an image, else a table"
    y, x = np.mgrid[0:size, 0:size] / size
    pixels = np.stack([x, y, 1 - x * y], axis=-1).astype(np.float32)
    plexure.display(pixels[..., 0], "red channel (two axes: a table)")
    plexure.display(pixels, "pixels (three axes: an image)")
    plexure.display(
        pl.DataFrame({"column": range(size), "mean": pixels.mean(axis=(0, 2))}), "means"
    )
    plexure.display(plexure.Image(pixels), "an Image")
    return pixels


@node(lazy=True)
def breaks(count: int = 3) -> int:
    "What it displayed before it failed is there"
    for i in range(count):
        plexure.display(i, "reached")
    raise RuntimeError("stopped on purpose")


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
