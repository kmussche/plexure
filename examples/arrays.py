"""Arrays shown as a grid of numbers: one or two axes, from numpy, torch or jax.

Run `python examples/arrays.py` to open it in the native UI, or
`python examples/arrays.py --web` to serve it in the web UI.
"""

import sys

import numpy as np

import plexure
from plexure import bind, node


@node()
def signal(samples: int = 200, frequency: float = 3.0) -> np.ndarray:
    "One axis: a column of values (the float format menu of its tab rounds them)"
    t = np.linspace(0, 1, samples, dtype=np.float32)
    return np.sin(2 * np.pi * frequency * t)


@node()
def multiplication(size: int = 12) -> np.ndarray:
    "Two axes: the columns are numbered, the rows are counted by the table"
    return np.arange(1, size + 1)[:, None] * np.arange(1, size + 1)


@node()
def volumes(count: int = 4) -> np.ndarray:
    "Three axes cannot be shown, so this has the text and its shape"
    return np.random.default_rng(0).normal(size=(count, 5, 6))


@node()
@bind(batch=volumes)
def volume(batch: np.ndarray, index: int = 0) -> np.ndarray:
    "To see a batch, pick one with a node of your own: `index` is a parameter"
    return batch[index % len(batch)].round(3)


@node()
@bind(grid=multiplication, wave=signal)
def results(grid: np.ndarray, wave: np.ndarray) -> dict:
    "Arrays inside a dict or list have a button of their own"
    return {"grid": grid, "wave": wave, "evens": grid[grid % 2 == 0]}


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
