"""The matplotlib backend of the worker (``MPLBACKEND=module://plexure._backend``):
Agg, with timers which only run when the UI of an interactive plot says that time
has passed. That is how animations work without a GUI of matplotlib's own.

Importing it imports matplotlib.
"""

import time
import weakref

from matplotlib.backend_bases import FigureManagerBase, TimerBase
from matplotlib.backends.backend_agg import FigureCanvasAgg

# The timers of every figure, started or not. Weak both ways: a timer is kept by
# whoever uses it, such as an animation the node keeps a reference to.
TIMERS: "weakref.WeakKeyDictionary" = weakref.WeakKeyDictionary()
# An interval is over slightly before it is: what asks for a tick has a clock of
# its own.
EARLY = 0.8


class Timer(TimerBase):
    """Fires when :func:`tick` finds it due."""

    def __init__(self, interval=None, callbacks=None) -> None:
        self.running = False
        self.fired = 0.0
        super().__init__(interval=interval, callbacks=callbacks)

    def _timer_start(self) -> None:
        self.running = True
        self.fired = time.monotonic()

    def _timer_stop(self) -> None:
        self.running = False

    def fire_if_due(self, now: float) -> None:
        if self.running and now - self.fired >= self.interval / 1000 * EARLY:
            self.fired = now
            if self.single_shot:
                self.running = False
            self._on_timer()  # pyright: ignore[reportAttributeAccessIssue]


def running(figure) -> list[Timer]:
    return [timer for timer in TIMERS.get(figure, ()) if timer.running]


def interval(figure) -> int | None:
    """Milliseconds until a tick is wanted again; ``None`` if no timer runs."""
    return min((timer.interval for timer in running(figure)), default=None)


def tick(figure) -> None:
    """Runs the timers of ``figure`` which are due."""
    now = time.monotonic()
    for timer in running(figure):
        timer.fire_if_due(now)


class FigureCanvas(FigureCanvasAgg):
    """An Agg canvas which notes what an interactive plot has to know."""

    # A drawing was asked for with ``draw_idle``.
    wanted = False
    # The pixels changed since they were last taken.
    changed = False

    def new_timer(self, interval=None, callbacks=None) -> Timer:
        timer = Timer(interval=interval, callbacks=callbacks)
        TIMERS.setdefault(self.figure, weakref.WeakSet()).add(timer)
        return timer

    def draw(self) -> None:
        self.wanted = False
        super().draw()
        self.changed = True

    def draw_idle(self, *args, **kwargs) -> None:
        self.wanted = True

    def blit(self, bbox=None) -> None:
        self.changed = True


FigureManager = FigureManagerBase
