"""Interactive plots: what the UI does with the mouse and keyboard becomes
matplotlib events on the figure, which is drawn again and sent as pixels (see
``plexure-core/src/interact.rs``).

The figure is the one the node returned, so that its callbacks and widgets work.
Importing this imports matplotlib.
"""

# Events are made and the toolbar is followed with what matplotlib keeps private.
# pyright: reportAttributeAccessIssue=false

import contextlib
import time
import traceback
from typing import Any

from matplotlib.backend_bases import (
    KeyEvent,
    LocationEvent,
    MouseEvent,
    NavigationToolbar2,
    ResizeEvent,
)

from plexure import _backend, _setter

# How much one step of the scroll wheel zooms (as ``SCROLL_ZOOM`` in
# ``plexure-core/src/interact.rs``, which previews it).
SCROLL_ZOOM = 1.2
# Seconds without scrolling after which more of it is another step of the history.
SCROLL_GAP = 0.5


class Toolbar(NavigationToolbar2):
    """The navigation of matplotlib; its buttons are drawn by the UI, as is the
    rectangle of a zoom."""

    message = ""

    def set_message(self, message) -> None:  # pyright: ignore[reportIncompatibleMethodOverride]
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

    def __init__(self, figure, own_layout: bool = False) -> None:
        self.figure = figure
        # Whether the plot lays itself out (plotnine), which cannot be overridden.
        self.own_layout = own_layout
        self.canvas = _backend.FigureCanvas(figure)
        self.toolbar = Toolbar(self.canvas)
        # As the node made it, to be put back after every request: downstream
        # nodes have the same figure.
        self.dpi = figure.dpi
        self.inches = tuple(figure.get_size_inches())
        # Width, height and percent of the dpi it was last drawn at.
        self.size: Any = None
        # The size the layout was last made for.
        self.laid_out: Any = None
        # The layout and aspect chosen in the tab at the last request.
        self.applied: Any = ("as_drawn", "as_drawn")
        # Where the layout engine of the override put the axes, to be set again
        # at the next request: the figure is put back after each.
        self.placed: Any = None
        # The limits of the axes before the data limits were extended to fill.
        self.limits: Any = {}
        # Whether a mouse button is held.
        self.held = set()
        # When scrolling last happened, while nothing else was done since.
        self.scrolled: float | None = None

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
                tb = error.__traceback__ and error.__traceback__.tb_next
                text = traceback.format_exception(type(error), error, tb)
                errors.append("".join(text).strip())
                traceback.print_exception(type(error), error, tb)

        # What callbacks set, by parameter.
        calls: dict = {}
        original = figure.get_size_inches().copy(), figure.dpi
        override = query.get("layout", "as_drawn"), query.get("aspect", "as_drawn")
        if self.own_layout:
            override = "as_drawn", override[1]
        undo = self.override(*override)
        try:
            size = query["width"], query["height"], query["dpi_percent"]
            dpi = self.dpi * size[2] / 100
            figure.dpi = dpi
            # Half a pixel more: matplotlib truncates.
            figure.set_size_inches(
                (size[0] + 0.5) / dpi, (size[1] + 0.5) / dpi, forward=False
            )
            changed = override != self.applied
            if changed:
                self.keep_limits(self.applied[1], override[1])
                self.applied = override
                self.placed = None
                # Laid out again, like for a new size.
                self.laid_out = None
            elif self.placed is not None and size == self.laid_out:
                for axes, (active, wanted) in self.placed.items():
                    axes._set_position(active, which="active")
                    axes._set_position(wanted, which="original")
            if size != self.size or changed:
                first = self.size is None
                self.size = size
                if not first:
                    attempt(ResizeEvent("resize_event", canvas)._process)
                attempt(self.draw)
            for event in query["events"]:
                # Only the user's own actions may set parameters, not timers.
                user = (
                    contextlib.nullcontext()
                    if event["kind"] == "tick"
                    else _setter.handling(calls)
                )
                # A GUI draws what was asked for before time passes: blitting
                # would take the old picture as the background of a new view.
                if canvas.wanted and event["kind"] == "tick":
                    attempt(self.draw)
                before = set(_backend.running(figure))
                with user:
                    attempt(self.event, event)
                resumed = set(_backend.running(figure)) - before
                if resumed:
                    attempt(self.restart_blitting, resumed)
                # Zooming and hit testing need the limits and layout as drawn.
                if canvas.wanted and event["kind"] in ("home", "back", "forward"):
                    attempt(self.draw)
            if canvas.wanted:
                attempt(self.draw)
            # Drawing a heavy plot is not a pause in scrolling.
            if self.scrolled is not None and any(
                event["kind"] == "scroll" for event in query["events"]
            ):
                self.scrolled = time.monotonic()
            stack = self.toolbar._nav_stack
            data = b""
            width, height = size[0], size[1]
            if canvas.changed or query.get("full"):
                if getattr(canvas, "renderer", None) is None:
                    attempt(self.draw)
                buffer: Any = canvas.buffer_rgba()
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
                "own_layout": self.own_layout,
                "back": stack._pos > 0,
                "forward": stack._pos < len(stack) - 1,
                "set": [[parameter, value] for parameter, value in calls.items()],
            }
            return meta, data
        finally:
            if override[0] != "as_drawn" and self.laid_out is not None:
                self.placed = {
                    axes: (axes._position.frozen(), axes._originalPosition.frozen())
                    for axes in figure.axes
                }
            undo()
            figure.dpi = original[1]
            figure.set_size_inches(original[0], forward=False)

    def keep_limits(self, before: str, now: str) -> None:
        """Extending the data limits to fill the area is not what the code drew:
        what they were comes back when the tab stops asking for it."""
        if now == "equal_fill" and before != "equal_fill":
            self.limits = {
                axes: (axes.get_xlim(), axes.get_ylim())
                for axes in self.figure.axes
                if axes.name == "rectilinear"
            }
        elif before == "equal_fill" and now != "equal_fill":
            for axes, (x, y) in self.limits.items():
                axes.set_xlim(x)
                axes.set_ylim(y)
            self.limits = {}

    def override(self, layout: str, aspect: str):
        """Sets the layout engine and aspects the tab chose, for one request.
        Returns what puts the figure back as the node made it."""
        figure = self.figure
        engine = figure.get_layout_engine()
        axes_list = list(figure.axes)
        before = [
            (
                axes,
                axes.get_aspect(),
                axes.get_adjustable(),
                axes._position.frozen(),
                axes._originalPosition.frozen(),
            )
            for axes in axes_list
        ]
        # What the figure's own layout made is kept, unless another one did.
        place = layout != "as_drawn"

        def undo() -> None:
            figure._layout_engine = engine
            for axes, kept, adjustable, active, wanted in before:
                axes._aspect = kept
                axes._adjustable = adjustable
                if not place:
                    continue
                axes._set_position(active, which="active")
                axes._set_position(wanted, which="original")

        if layout != "as_drawn":
            figure._layout_engine = None
            figure.set_layout_engine(layout)
        if aspect != "as_drawn":
            for axes in axes_list:
                if axes.name != "rectilinear" or axes.get_label() == "<colorbar>":
                    continue
                if aspect == "free":
                    axes.set_aspect("auto")
                    continue
                adjustable = "box"
                if aspect == "equal_fill":
                    shared = (
                        len(axes._shared_axes[name].get_siblings(axes)) > 1
                        for name in ("x", "y")
                    )
                    # Matplotlib refuses datalim with both axes shared.
                    adjustable = "box" if all(shared) else "datalim"
                axes.set_aspect("equal", adjustable=adjustable)
        return undo

    def restart_blitting(self, timers: set) -> None:
        """Has the blitted animations driven by ``timers``, just resumed, take
        their background again: paused, their artists are drawn as ordinary ones,
        and a background taken from such a picture shows them a second time."""
        callbacks = self.figure._canvas_callbacks.callbacks
        for reference in list(callbacks.get("resize_event", {}).values()):
            # Only animations which blit listen to the size of the figure.
            animation: Any = getattr(reference(), "__self__", None)
            if getattr(animation, "event_source", None) not in timers:
                continue
            # Draws all but the animated artists.
            self.draw()
            animation._blit_cache.clear()
            animation._blit_draw(animation._drawn_artists)

    def draw(self, relayout: bool = False) -> None:
        """Draws the figure. The layout is made for the size of the figure, at the
        first draw, when ``relayout`` and when the size changed, and kept while
        navigating: tick labels come and go, and the axes would change shape."""
        figure = self.figure
        engine = figure.get_layout_engine()
        if engine is None:
            self.canvas.draw()
            return
        try:
            figure._layout_engine = None
            if relayout or self.size != self.laid_out:
                self.laid_out = self.size
                self._layout(engine)
            self.canvas.draw()
        finally:
            figure._layout_engine = engine

    def _layout(self, engine) -> None:
        """Executes the layout engine from the labels of ticks in view only: those
        outside keep stale positions, and layouts such as plotnine's make room for
        them."""
        figure = self.figure
        # Places the labels for the limits now.
        self.canvas.draw()
        hidden = []
        for axes in figure.axes:
            for axis in (axes.xaxis, axes.yaxis):
                low, high = sorted(axis.get_view_interval())
                for tick in axis.get_major_ticks() + axis.get_minor_ticks():
                    location = tick.get_loc()
                    if low <= location <= high:
                        continue
                    for label in (tick.label1, tick.label2):
                        if label.get_visible():
                            label.set_visible(False)
                            hidden.append(label)
        try:
            engine.execute(figure)
        finally:
            for label in hidden:
                label.set_visible(True)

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
        # What may happen in the middle of scrolling, or else ends it.
        if kind not in ("scroll", "motion", "leave", "tick"):
            self.scrolled = None
        if kind == "tick":
            _backend.tick(self.figure)
            return
        if kind in ("home", "back", "forward", "pan", "zoom"):
            getattr(self.toolbar, kind)()
            if kind == "home":
                # The view the layout was made for, at the current size.
                self.laid_out = None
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
                # For Home to come back from, also after dragging a 3D plot,
                # which does not note the view it started from.
                self.remember_first()
                self.held.add(button)
                name, double = "button_press_event", event.get("double", False)
            else:
                self.held.discard(button)
                name, double = "button_release_event", False
            MouseEvent(name, canvas, x, y, button, dblclick=double)._process()
            if kind == "release":
                self.forget_repeat()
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

    def remember_first(self) -> None:
        """Notes the view as the first of the history, if there is none yet."""
        if self.toolbar._nav_stack() is None:
            self.toolbar.push_current()

    def forget_repeat(self) -> None:
        """Drops the latest view of the history if it is the one before again, as
        after a click which moved nothing."""
        stack = self.toolbar._nav_stack
        if stack._pos < 1 or stack._pos != len(stack) - 1:
            return
        latest, before = (
            repr([view for view, _ in entry.values()])
            for entry in (stack[-1], stack[-2])
        )
        if latest == before:
            del stack._elements[-1]
            stack._pos -= 1

    def scroll(self, x: float, y: float, step: float) -> None:
        """A ``scroll_event`` for the figure; unless it has callbacks for those,
        also zooms the axes under the pointer, which matplotlib itself does not.
        Scrolling without a pause is one step of the history."""
        canvas = self.canvas
        own = _own_scrolling(self.figure)
        button = "up" if step > 0 else "down"
        event = MouseEvent("scroll_event", canvas, x, y, button, step=step)  # pyright: ignore[reportArgumentType]
        event._process()
        axes = event.inaxes
        # With a key held, matplotlib 3.11 and later zoom themselves.
        if own or event.key or axes is None or not axes.get_navigate():
            return
        if axes.name not in ("rectilinear", "3d"):
            return
        now = time.monotonic()
        going_on = self.scrolled is not None and now - self.scrolled < SCROLL_GAP
        self.scrolled = now
        self.remember_first()
        factor = SCROLL_ZOOM**-step
        if axes.name == "rectilinear":
            box = axes.bbox
            corners = [
                (x + (box.x0 - x) * factor, y + (box.y0 - y) * factor),
                (x + (box.x1 - x) * factor, y + (box.y1 - y) * factor),
            ]
            (x0, y0), (x1, y1) = axes.transData.inverted().transform(corners)
            axes.set_xlim(x0, x1)
            axes.set_ylim(y0, y1)
        else:
            for name in "xyz":
                low, high = getattr(axes, f"get_{name}lim")()
                middle, half = (low + high) / 2, (high - low) / 2 * factor
                getattr(axes, f"set_{name}lim")(middle - half, middle + half)
        if going_on:
            # In place of what the scrolling led to so far.
            self.toolbar._nav_stack.back()
        self.toolbar.push_current()
        canvas.draw_idle()
