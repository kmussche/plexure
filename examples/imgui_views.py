"""Views drawn with Dear ImGui (experimental): `plexure.ImGui`.

Needs `imgui-bundle` and `numpy`. The function of a view runs in plexure's Python
process once for every frame; there is no window of its own, the UI paints what it
draws. Keep nodes stateless: what should last goes into parameters, which views set
with `plexure.setter`. ImmVision also needs OpenGL, which plexure gets without a
window through EGL (Linux).

Open a view with its button. Drag the slider of `controls` and see `wave`, ImPlot
(drag to pan, wheel to zoom) and `signal` follow.

Run `python examples/imgui_views.py` to open it in the native UI, or
`python examples/imgui_views.py --web` to serve it in the web UI.
"""

# imgui_bundle is not installed everywhere plexure is.
# pyright: reportMissingImports=false

import sys

import numpy as np
from imgui_bundle import imgui, immvision, implot

import plexure
from plexure import Parameter, SetValue, bind, node, setter

frequency = Parameter[float]("frequency", min=0.5, max=10.0, default=2.0)
rings = Parameter[int]("rings", min=1, max=20, default=5)


@node()
@bind(value=frequency, set_frequency=setter(frequency))
def controls(value: float, set_frequency: SetValue[float]) -> plexure.ImGui:
    "Widgets of Dear ImGui; the slider and buttons set the parameter `frequency`"

    def draw() -> None:
        imgui.text(f"frequency is {value:.2f}")
        changed, moved = imgui.slider_float("frequency", value, 0.5, 10.0)
        if changed:
            set_frequency(moved)
        if imgui.button("halve"):
            set_frequency(max(value / 2, 0.5))
        imgui.same_line()
        if imgui.button("double"):
            set_frequency(min(value * 2, 10.0))
        imgui.separator()
        if imgui.collapsing_header("a tree and a table"):
            if imgui.tree_node("opening this lasts, as plexure keeps the layout"):
                imgui.text("even when the node runs again")
                imgui.tree_pop()
            flags = imgui.TableFlags_.borders.value | imgui.TableFlags_.row_bg.value
            if imgui.begin_table("squares", 3, flags):
                for row in range(5):
                    imgui.table_next_row()
                    for column, number in enumerate((row, row**2, row**3)):
                        imgui.table_set_column_index(column)
                        imgui.text(str(number))
                imgui.end_table()

    return plexure.ImGui(draw)


@node()
@bind(hertz=frequency)
def signal(hertz: float) -> list:
    "The samples of a sine"
    t = np.linspace(0, 1, 500)
    return np.sin(2 * np.pi * hertz * t).tolist()


@node()
@bind(samples=signal)
def wave(samples: list) -> plexure.ImGui:
    "An ImPlot plot of `signal`"
    y = np.array(samples)
    x = np.linspace(0, 1, len(y))

    def draw() -> None:
        if implot.begin_plot("signal", (-1, -1)):
            implot.setup_axes("seconds", "value")
            implot.plot_line("sine", x, y)
            implot.end_plot()

    return plexure.ImGui(draw)


@node()
def moving(speed: float = 1.0) -> plexure.ImGui:
    "Moves on its own: drawn 30 times a second while open"

    def draw() -> None:
        t = np.linspace(0, 4 * np.pi, 300)
        if implot.begin_plot("waves", (-1, -1)):
            implot.setup_axis_limits(implot.ImAxis_.y1, -1.5, 1.5)
            implot.plot_line("moving", t, np.sin(t + speed * imgui.get_time() * 3))
            implot.end_plot()

    return plexure.ImGui(draw, fps=30)


@node()
@bind(count=rings)
def inspect(count: int) -> plexure.ImGui:
    "An image in ImmVision: zoom with the wheel, drag to pan, hover for values"
    y, x = np.mgrid[-1:1:256j, -1:1:256j]
    image = ((np.cos(count * np.pi * np.hypot(x, y)) + 1) * 127.5).astype(np.uint8)
    params = immvision.ImageParams()
    params.image_display_size = (400, 400)
    params.refresh_image = True

    def draw() -> None:
        immvision.use_rgb_color_order()
        immvision.image("rings", image, params)
        # Once per result: ImmVision keeps what it made of it.
        params.refresh_image = False

    return plexure.ImGui(draw)


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
