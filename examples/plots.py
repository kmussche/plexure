"""Matplotlib figures as node outputs.

Run `python examples/plots.py` to open it in the native UI, or
`python examples/plots.py --web` to serve it in the web UI.
"""

import sys

import matplotlib.pyplot as plt
import numpy as np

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


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
