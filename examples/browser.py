"""Nodes computed in the browser by the web UI: the server prepares the data, and
filtering and plotting it happen where it is looked at. Needs `plexure pyodide fetch` (except with the nix package)
(the nix package has it); the native UI runs all nodes itself.

Run `python examples/browser.py` to serve it in the web UI.
"""

import matplotlib.pyplot as plt
import numpy as np
import polars as pl
from matplotlib.figure import Figure

import plexure
from plexure import bind, node


@node()
def measurements(count: int = 2000, seed: int = 1) -> pl.DataFrame:
    "Computed by the server, and sent to the browser once"
    random = np.random.default_rng(seed)
    x = random.uniform(0, 10, count)
    return pl.DataFrame({"x": x, "y": np.sin(x) + random.normal(0, 0.3, count)})


@node(browser=True)
@bind(frame=measurements)
def selected(frame: pl.DataFrame, low: float = 2.0, high: float = 8.0) -> pl.DataFrame:
    "Changing the limits does not involve the server's computations"
    return frame.filter(pl.col("x").is_between(low, high))


@node(browser=True)
@bind(frame=selected)
def scatter(frame: pl.DataFrame, size: float = 4.0) -> Figure:
    figure, axes = plt.subplots()
    axes.scatter(frame["x"].to_numpy(), frame["y"].to_numpy(), s=size)
    axes.set(xlabel="x", ylabel="y")
    return figure


if __name__ == "__main__":
    plexure.show(web=True)
