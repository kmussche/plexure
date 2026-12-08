"""Matplotlib figures and plotnine plots as node outputs.

Plots are interactive (see ``interactive.py``). Unchecking "Interactive" in the bar
of a plot's tab shows a picture instead, with a choice of backend and resolution.
``@plot`` says how the plots of a node are shown until chosen there. For an
interactive plot the bar also has "Layout" (as drawn, tight, constrained) and "Aspect"
(as drawn, equal, equal filling the area, free), which override what the code set up,
for that tab only.

To compare plots for two values of ``frequency``, use "Duplicate tab" (🗐 in the bar of a
plot's tab, or right-click the tab): the copy fixes ``frequency`` and the other values
for itself ("📌 Values"), whatever the inputs say. For a set of values to keep, with a
name, make a scope ("📑 Scopes" beside "Reset" in the inputs): say "fast" with
``frequency`` 5 and ``points`` 50, which the outputs and tabs opened from there show,
while the root keeps its values.

Run `python examples/plots.py` to open it in the native UI, or
`python examples/plots.py --web` to serve it in the web UI.
"""

import sys

import matplotlib.pyplot as plt
import numpy as np
import pandas as pd
import plotnine as p9
from matplotlib.figure import Figure
from plotnine.composition import Compose

import plexure
from plexure import bind, node, plot


@node()
def waves(frequency: float = 1.0, points: int = 500) -> dict:
    x = np.linspace(0, 2 * np.pi, points)
    return {"x": x, "sin": np.sin(frequency * x), "cos": np.cos(frequency * x)}


@node()
@bind(data=waves)
def curves(data: dict) -> Figure:
    "A figure, which can be panned and zoomed"
    fig, axes = plt.subplots()
    axes.plot(data["x"], data["sin"], label="sin")
    axes.plot(data["x"], data["cos"], label="cos")
    axes.set_xlabel("x")
    axes.legend()
    return fig


@node()
@bind(data=waves)
def interference(data: dict) -> Figure:
    "An image: in a wide tab, try Aspect: Equal, filling the area, in the bar of its tab"
    fig, axes = plt.subplots()
    axes.imshow(np.outer(data["sin"], data["cos"]), cmap="viridis")
    return fig


@node()
@bind(data=waves)
def several(data: dict) -> dict[str, Figure]:
    "Figures can be inside structured values too"
    figures = {}
    for name in ["sin", "cos"]:
        figures[name], axes = plt.subplots(figsize=(4, 3))
        axes.hist(data[name], bins=30)
        axes.set_title(f"distribution of {name}")
    return figures


@node()
@bind(data=waves)
@plot(backend="svg")
def lines(data: dict) -> p9.ggplot:
    "A plotnine plot, drawn as SVG, which stays sharp when zoomed in"
    table = pd.DataFrame(data).melt(id_vars="x", var_name="wave", value_name="y")
    return (
        p9.ggplot(table, p9.aes("x", "y", color="wave"))
        + p9.geom_line()
        + p9.labs(title="waves")
    )


@node()
@plot(resolution="area")
def scatter(points: int = 200, groups: int = 3) -> p9.ggplot:
    "A picture drawn at the size of its tab; shapes without a color follow dark mode"
    rng = np.random.default_rng(0)
    table = pd.DataFrame(
        {
            "x": rng.normal(size=points),
            "y": rng.normal(size=points),
            "group": [f"group {i % max(groups, 1)}" for i in range(points)],
        }
    )
    return p9.ggplot(table, p9.aes("x", "y")) + p9.geom_point() + p9.facet_wrap("group")


@node()
@bind(data=waves)
def overview(data: dict) -> Compose:
    "A composition of plotnine plots: shown, drawn and themed like one plot"
    table = pd.DataFrame(data)
    sin = p9.ggplot(table, p9.aes("x", "sin")) + p9.geom_line()
    histogram = p9.ggplot(table, p9.aes("cos")) + p9.geom_histogram(bins=20)
    return sin | histogram


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
