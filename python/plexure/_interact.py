"""Interactive plots: what the UI does with the mouse and keyboard becomes
matplotlib events on the figure, which is drawn again and sent as pixels (see
``plexure-core/src/interact.rs``).

The figure is the one the node returned, so that its callbacks and widgets work.
Importing this imports matplotlib.
"""

import traceback

from matplotlib.backend_bases import (
    KeyEvent,
    LocationEvent,
    MouseEvent,
    NavigationToolbar2,
    ResizeEvent,
)

from plexure import _backend

# How much one step of the scroll wheel zooms (as ``SCROLL_ZOOM`` in
# ``plexure-core/src/interact.rs``, which previews it).
SCROLL_ZOOM = 1.2


class Toolbar(NavigationToolbar2):
    """The navigation of matplotlib; its buttons are drawn by the UI, as is the
    rectangle of a zoom."""

    message = ""

    def set_message(self, message) -> None:
        self.message = message

    def draw_rubberband(self, event, x0, y0, x1, y1) -> None:
        pass

    def remove_rubberband(self) -> None:
        pass

    def save_figure(self, *args) -> None:
        pass


def _own_scrolling(figure) -> bool:
    """Whether something other than matplotlib itself listens to the wheel."""
    references = figure._canvas_callbacks.callbacks.get("scroll_event", {})
    return any(
        not (getattr(ref(), "__module__", None) or "").startswith("matplotlib.")
        for ref in list(references.values())
        if ref() is not None
    )


def _color(color) -> list[int]:
    from matplotlib.colors import to_rgba

    return [round(255 * part) for part in to_rgba(color)]


class Interaction:
    """What is going on with one interactive figure."""

    def __init__(self, figure) -> None:
        self.figure = figure
        self.canvas = _backend.FigureCanvas(figure)
        self.toolbar = Toolbar(self.canvas)
        # As the node made it, to be put back after every request: downstream
        # nodes have the same figure.
        self.dpi = figure.dpi
        self.inches = tuple(figure.get_size_inches())
        # Width, height and percent of the dpi it was last drawn at.
        self.size = None
        # Whether a mouse button is held.
        self.held = set()

    def handle(self, query: dict) -> tuple[dict, bytes]:
        """Deals with the events of a query: what the figure now looks like (but
        for the pixels) and the pixels, empty if they did not change."""
        figure, canvas = self.figure, self.canvas
        # Something else may have taken it, such as ``savefig`` of another format.
        figure.set_canvas(canvas)
        canvas.toolbar = self.toolbar
        errors: list[str] = []

        def attempt(function, *args) -> None:
            try:
                function(*args)
            except Exception as error:
                # Without the frame of this function.
                tb = error.__traceback__.tb_next
                text = traceback.format_exception(type(error), error, tb)
                errors.append("".join(text).strip())
                traceback.print_exception(type(error), error, tb)

        original = figure.get_size_inches().copy(), figure.dpi
        try:
            size = query["width"], query["height"], query["dpi_percent"]
            dpi = self.dpi * size[2] / 100
            figure.dpi = dpi
            # Half a pixel more: matplotlib truncates.
            figure.set_size_inches(
                (size[0] + 0.5) / dpi, (size[1] + 0.5) / dpi, forward=False
            )
            if size != self.size:
                first = self.size is None
                self.size = size
                if not first:
                    attempt(ResizeEvent("resize_event", canvas)._process)
                attempt(self.draw)
            for event in query["events"]:
                attempt(self.event, event)
                # Zooming and hit testing need the limits and layout as drawn.
                if canvas.wanted and event["kind"] in ("home", "back", "forward"):
                    attempt(self.draw)
            if canvas.wanted:
                attempt(self.draw)
            data = b""
            width, height = size[0], size[1]
            if canvas.changed or query.get("full"):
                if getattr(canvas, "renderer", None) is None:
                    attempt(self.draw)
                buffer = canvas.buffer_rgba()
                height, width = buffer.shape[0], buffer.shape[1]
                data = bytes(buffer)
                canvas.changed = False
            meta = {
                "width": width,
                "height": height,
                "axes": self.axes(height),
                "mode": {"pan/zoom": "pan", "zoom rect": "zoom"}.get(
                    str(self.toolbar.mode), "none"
                ),
                "message": str(self.toolbar.message),
                "error": errors[-1] if errors else None,
                "timer_ms": _backend.interval(figure),
            }
            return meta, data
        finally:
            figure.dpi = original[1]
            figure.set_size_inches(original[0], forward=False)

    def draw(self) -> None:
        figure = self.figure
        engine = figure.get_layout_engine()
        # While dragging, the layout stays: computing it takes long, and the axes
        # would move under the pointer.
        if engine is not None and self.held:
            figure._layout_engine = None
            try:
                self.canvas.draw()
            finally:
                figure._layout_engine = engine
        else:
            self.canvas.draw()

    def axes(self, height: int) -> list[dict]:
        """The areas which can be navigated, in pixels from the top left."""
        areas = []
        for axes in self.figure.axes:
            if axes.name != "rectilinear" or not axes.get_navigate():
                continue
            box = axes.bbox
            areas.append(
                {
                    "rect": [box.x0, height - box.y1, box.x1, height - box.y0],
                    "color": _color(axes.get_facecolor()),
                }
            )
        return areas

    def event(self, event: dict) -> None:
        canvas, kind = self.canvas, event["kind"]
        if kind == "tick":
            _backend.tick(self.figure)
            return
        if kind in ("home", "back", "forward", "pan", "zoom"):
            getattr(self.toolbar, kind)()
            canvas.draw_idle()
            return
        if kind == "leave":
            LocationEvent("figure_leave_event", canvas, 0, 0)._process()
            self.toolbar.set_message("")
            return
        # From the top left there, from the bottom left here.
        x, y = event["x"], self.size[1] - event["y"]
        if kind == "motion":
            MouseEvent(
                "motion_notify_event", canvas, x, y, buttons=frozenset(self.held)
            )._process()
        elif kind in ("press", "release"):
            button = event["button"]
            if kind == "press":
                self.held.add(button)
                name, double = "button_press_event", event.get("double", False)
            else:
                self.held.discard(button)
                name, double = "button_release_event", False
            MouseEvent(name, canvas, x, y, button, dblclick=double)._process()
            # The layout may have been held back.
            if not self.held and self.figure.get_layout_engine() is not None:
                canvas.draw_idle()
        elif kind == "scroll":
            self.scroll(x, y, event["step"])
        elif kind == "key":
            name = "key_press_event" if event["down"] else "key_release_event"
            KeyEvent(name, canvas, event["key"], x, y)._process()
        else:
            raise ValueError(f"unknown event {kind}")

    def scroll(self, x: float, y: float, step: float) -> None:
        """A ``scroll_event`` for the figure; unless it has callbacks for those,
        also zooms the axes under the pointer, which matplotlib itself does not."""
        canvas = self.canvas
        own = _own_scrolling(self.figure)
        button = "up" if step > 0 else "down"
        event = MouseEvent("scroll_event", canvas, x, y, button, step=step)
        event._process()
        axes = event.inaxes
        # With a key held, matplotlib 3.11 and later zoom themselves.
        if own or event.key or axes is None or not axes.get_navigate():
            return
        factor = SCROLL_ZOOM**-step
        if axes.name == "rectilinear":
            # For Home to come back from.
            if self.toolbar._nav_stack() is None:
                self.toolbar.push_current()
            box = axes.bbox
            corners = [
                (x + (box.x0 - x) * factor, y + (box.y0 - y) * factor),
                (x + (box.x1 - x) * factor, y + (box.y1 - y) * factor),
            ]
            (x0, y0), (x1, y1) = axes.transData.inverted().transform(corners)
            axes.set_xlim(x0, x1)
            axes.set_ylim(y0, y1)
            self.toolbar.push_current()
        elif axes.name == "3d":
            for name in "xyz":
                low, high = getattr(axes, f"get_{name}lim")()
                middle, half = (low + high) / 2, (high - low) / 2 * factor
                getattr(axes, f"set_{name}lim")(middle - half, middle + half)
        canvas.draw_idle()
