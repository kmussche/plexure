"""Images as node outputs: arrays with `@image`, and PIL images.

Right-click the tab of an image and choose "Export…" to write it to a file, or
"Add exporter…" to keep it written as it changes (see "Exporting images and plots"
in the guide). The files go below the base directory you choose (the root by default),
by a pattern such as `{node}.png`; a file which exists is not overwritten until you
confirm it.

Run `python examples/images.py` to open it in the native UI, or
`python examples/images.py --web` to serve it in the web UI.
"""

import sys

import numpy as np
from PIL import Image, ImageDraw

import plexure
from plexure import bind, image, node


@node()
@image(dims="HxWx3")
def gradient(width: int = 320, height: int = 200) -> np.ndarray:
    "An RGB image: uint8 is shown from 0 to 255"
    y, x = np.mgrid[0:height, 0:width]
    blue = np.full_like(x, 128)
    channels = [x * 255 // max(width - 1, 1), y * 255 // max(height - 1, 1), blue]
    return np.stack(channels, axis=-1).astype(np.uint8)


@node()
@image(dims="Bx1xHxW", vmin=-1, vmax=1)
def waves(count: int = 16) -> np.ndarray:
    "A batch of gray images, channels first as in torch"
    x = np.linspace(0, 2 * np.pi, 128, dtype=np.float32)
    rings = np.sqrt((x - np.pi) ** 2 + (x[:, None] - np.pi) ** 2)
    return np.stack([np.sin(rings * (i + 1))[None] for i in range(count)])


@node()
@bind(pixels=gradient)
def labelled(pixels: np.ndarray) -> Image.Image:
    "PIL images are shown without a decorator"
    picture = Image.fromarray(pixels)
    ImageDraw.Draw(picture).text((10, 10), "plexure", fill="white")
    return picture


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
