"""Matplotlib figures and plotnine plots as node outputs.

Right-click the tab of a plot for its settings: the backend and the resolution.

Run `python examples/plots.py` to open it in the native UI, or
`python examples/plots.py --web` to serve it in the web UI.
"""

import sys

import matplotlib.pyplot as plt
import numpy as np
import pandas as pd
import plotnine as p9

import plexure
from plexure import bind, node


@node()
def waves(frequency: float = 1.0, points: int = 500) -> dict:
    x = np.linspace(0, 2 * np.pi, points)
    return {"x": x, "sin": np.sin(frequency * x), "cos": np.cos(frequency * x)}


@node()
@bind(data=waves)
def plot(data: dict) -> plt.Figure:
    "A figure is shown as a picture of the plot"
    fig, axes = plt.subplots()
    axes.plot(data["x"], data["sin"], label="sin")
    axes.plot(data["x"], data["cos"], label="cos")
    axes.set_xlabel("x")
    axes.legend()
    return fig


@node()
@bind(data=waves)
def several(data: dict) -> dict[str, plt.Figure]:
    "Figures can be inside structured values too"
    figures = {}
    for name in ["sin", "cos"]:
        figures[name], axes = plt.subplots(figsize=(4, 3))
        axes.hist(data[name], bins=30)
        axes.set_title(f"distribution of {name}")
    return figures


@node()
@bind(data=waves)
def lines(data: dict) -> p9.ggplot:
    "A plotnine plot, which is shown like a figure"
    table = pd.DataFrame(data).melt(id_vars="x", var_name="wave", value_name="y")
    return (
        p9.ggplot(table, p9.aes("x", "y", color="wave"))
        + p9.geom_line()
        + p9.labs(title="waves")
    )


@node()
def scatter(points: int = 200, groups: int = 3) -> p9.ggplot:
    "Facets, and shapes without a color of their own, which follow dark mode"
    rng = np.random.default_rng(0)
    table = pd.DataFrame(
        {
            "x": rng.normal(size=points),
            "y": rng.normal(size=points),
            "group": [f"group {i % max(groups, 1)}" for i in range(points)],
        }
    )
    return p9.ggplot(table, p9.aes("x", "y")) + p9.geom_point() + p9.facet_wrap("group")


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
