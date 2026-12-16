"""Interactive matplotlib plots: the mouse and keyboard go to matplotlib.

Open a plot with its button. Pan (✋) and zoom (🔍) work as in matplotlib, the wheel
zooms around the pointer, and 3D plots rotate when dragged. Widgets, callbacks and
animations of the figure work too. Plots are interactive unless their node or the
checkbox in their tab says otherwise.

Run `python examples/interactive.py` to open it in the native UI, or
`python examples/interactive.py --web` to serve it in the web UI.
"""

import logging
import sys

import matplotlib.pyplot as plt
import numpy as np
from matplotlib.animation import FuncAnimation
from matplotlib.figure import Figure
from matplotlib.widgets import Button, Slider

import plexure
from plexure import node

logger = logging.getLogger(__name__)


@node()
def walk(steps: int = 100_000, seed: int = 1) -> Figure:
    "Pan and zoom into a long random walk; two axes which share x"
    random = np.random.default_rng(seed)
    position = np.cumsum(random.standard_normal(max(steps, 2)))
    figure, (top, bottom) = plt.subplots(2, sharex=True, layout="constrained")
    top.plot(position, linewidth=0.8)
    top.set_title("position")
    bottom.plot(np.diff(position), linewidth=0.5)
    bottom.set_title("step")
    return figure


@node()
def surface(ripples: float = 1.0) -> Figure:
    "Drag to rotate, scroll to zoom"
    x, y = np.meshgrid(np.linspace(-3, 3, 60), np.linspace(-3, 3, 60))
    figure = plt.figure(layout="constrained")
    axes = figure.add_subplot(projection="3d")
    axes.plot_surface(x, y, np.cos(ripples * np.hypot(x, y) * 2), cmap="viridis")
    return figure


@node()
def widgets() -> Figure:
    "Matplotlib's own widgets"
    x = np.linspace(0, 2 * np.pi, 500)
    figure, axes = plt.subplots()
    figure.subplots_adjust(bottom=0.25)
    (line,) = axes.plot(x, np.sin(x))
    axes.set_ylim(-2.2, 2.2)
    frequency = Slider(
        figure.add_axes((0.2, 0.12, 0.6, 0.04)), "frequency", 0.1, 8, valinit=1
    )
    amplitude = Slider(
        figure.add_axes((0.2, 0.06, 0.6, 0.04)), "amplitude", 0, 2, valinit=1
    )
    reset = Button(figure.add_axes((0.82, 0.9, 0.12, 0.06)), "reset")

    def draw(_):
        line.set_ydata(amplitude.val * np.sin(frequency.val * x))
        figure.canvas.draw_idle()

    frequency.on_changed(draw)
    amplitude.on_changed(draw)
    reset.on_clicked(lambda _: (frequency.reset(), amplitude.reset()))
    # Widgets stop working once nothing refers to them any more.
    figure.widgets = frequency, amplitude, reset  # pyright: ignore[reportAttributeAccessIssue]
    return figure


@node()
def picking(points: int = 60) -> Figure:
    "Callbacks of the figure: click points, click elsewhere to add one"
    random = np.random.default_rng(2)
    x, y = list(random.uniform(0, 1, points)), list(random.uniform(0, 1, points))
    figure, axes = plt.subplots()
    scatter = axes.scatter(x, y, picker=True)
    axes.set(xlim=(0, 1), ylim=(0, 1), title="click a point")
    marker = axes.scatter([], [], s=200, facecolors="none", edgecolors="red")
    picked = []

    def pick(event):
        index = event.ind[0]
        picked[:] = [index]
        marker.set_offsets([[x[index], y[index]]])
        axes.set_title(f"point {index} at ({x[index]:.2f}, {y[index]:.2f})")
        # What callbacks log is shown in the Logging view.
        logger.warning("picked point %s", index)
        figure.canvas.draw_idle()

    def click(event):
        picked_one, _ = scatter.contains(event)
        toolbar = figure.canvas.toolbar
        # Not while panning or zooming.
        if event.inaxes is not axes or picked_one or (toolbar and toolbar.mode):
            return
        x.append(event.xdata)
        y.append(event.ydata)
        scatter.set_offsets(np.column_stack([x, y]))
        axes.set_title(f"{len(x)} points")
        figure.canvas.draw_idle()

    figure.canvas.mpl_connect("pick_event", pick)
    figure.canvas.mpl_connect("button_press_event", click)
    return figure


@node()
def animation(speed: float = 1.0) -> Figure:
    "An animation; blit=True redraws only what moves, which is much faster"
    x = np.linspace(0, 4 * np.pi, 400)
    figure, axes = plt.subplots()
    (line,) = axes.plot(x, np.sin(x))
    axes.set(ylim=(-1.2, 1.2), title="click to pause")

    def step(frame):
        line.set_ydata(np.sin(x - speed * frame / 10))
        return (line,)

    running = FuncAnimation(
        figure, step, interval=25, blit=True, cache_frame_data=False
    )
    # Kept with the figure: an animation nothing refers to stops.
    figure.animation = running  # pyright: ignore[reportAttributeAccessIssue]
    paused = []

    def toggle(_):
        toolbar = figure.canvas.toolbar
        # Not while panning or zooming.
        if toolbar and toolbar.mode:
            return
        paused[:] = [] if paused else [True]
        if paused:
            running.pause()
        else:
            running.resume()

    figure.canvas.mpl_connect("button_press_event", toggle)
    return figure


@node(browser=True)
def in_the_browser(harmonics: int = 3) -> Figure:
    "A browser node: the web UI computes and draws it in the browser"
    x = np.linspace(-np.pi, np.pi, 1000)
    terms = [np.sin((2 * k + 1) * x) / (2 * k + 1) for k in range(max(harmonics, 1))]
    figure, axes = plt.subplots()
    axes.plot(x, 4 / np.pi * np.sum(terms, axis=0))
    figure.subplots_adjust(bottom=0.2)
    shift = Slider(figure.add_axes((0.2, 0.06, 0.6, 0.04)), "shift", -3, 3, valinit=0)
    shift.on_changed(
        lambda value: axes.lines[0].set_xdata(x + value) or figure.canvas.draw_idle()
    )
    figure.shift = shift  # pyright: ignore[reportAttributeAccessIssue]
    return figure


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
