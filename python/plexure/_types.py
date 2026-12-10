"""Types of the functions nodes are given, to annotate their inputs with."""

import threading
from collections.abc import Callable, Iterable, Iterator, Mapping
from typing import Protocol, TypeVar

_T = TypeVar("_T")


class SetProgress(Protocol):
    """What a node gets for an input annotated with it: ``set_progress(n, total)``,
    where ``n`` is the amount done so far and ``total``, if known, the amount there
    is to do."""

    def __call__(self, n: float, total: float | None = None) -> None: ...


class ShouldStop(Protocol):
    """What a node gets for an input annotated with it: a function returning
    ``True`` once the run is to stop."""

    def __call__(self) -> bool: ...


# What ``setter(parameter)`` gives a node, ``SetValue[int]`` for an ``int``
# parameter: it sets the parameter, ``None`` unsets it.
SetValue = Callable[[_T | None], None]


class Cancelled(Exception):
    """Raised by :meth:`Run.check_cancel` and :meth:`Run.track` once the run is to
    stop. What the node does after that is discarded, and it is not shown as
    failed."""


class Run:
    """What a node gets for an input annotated ``plexure.Run``: its progress and
    whether it is to stop, in one object. Such a node can be cancelled.

    >>> run = Run.null()
    >>> sum(run.track(range(4)))
    6
    """

    def __init__(
        self,
        progress: SetProgress | None = None,
        stop: ShouldStop | None = None,
    ) -> None:
        self._progress = progress
        self._stop = stop
        self._lock = threading.Lock()
        self._done = 0.0
        self._total: float | None = None

    @classmethod
    def null(cls) -> "Run":
        """A run which reports nowhere and is never cancelled, to call a node
        yourself: ``total(Run.null())``."""
        return cls()

    def __repr__(self) -> str:
        return "<run>"

    def progress(self, n: float, total: float | None = None) -> None:
        """Says that ``n`` is done, of ``total`` if known (else of the last
        total). May be called often and from any thread."""
        with self._lock:
            self._done = n
            if total is not None:
                self._total = total
            total = self._total
        if self._progress is not None:
            self._progress(n, total)

    def advance(self, k: float = 1) -> None:
        """Adds ``k`` to the amount done, like ``update`` of a ``tqdm`` bar."""
        with self._lock:
            self._done += k
            n, total = self._done, self._total
        if self._progress is not None:
            self._progress(n, total)

    @property
    def total(self) -> float | None:
        """The amount there is to do, if known; it may be set once it is."""
        return self._total

    @total.setter
    def total(self, total: float | None) -> None:
        with self._lock:
            self._total = total
            n = self._done
        if self._progress is not None:
            self._progress(n, total)

    @property
    def cancelled(self) -> bool:
        """Whether the run is to stop: the user cancelled it, its inputs changed,
        or the file is reloaded or closed."""
        return self._stop is not None and self._stop()

    def check_cancel(self) -> None:
        """Raises :class:`Cancelled` if the run is to stop."""
        if self.cancelled:
            raise Cancelled

    def track(self, iterable: Iterable[_T], total: float | None = None) -> Iterator[_T]:
        """Gives what ``iterable`` gives and reports progress, like ``tqdm``. The
        total is ``total``, else the length of ``iterable`` if it has one. Before
        each item it checks for cancel (:meth:`check_cancel`). In a nested loop
        the latest report is shown."""
        if total is None:
            try:
                total = len(iterable)  # type: ignore[arg-type]  # pyright: ignore[reportArgumentType]
            except TypeError:
                pass
        n = 0
        self.progress(n, total)
        for item in iterable:
            self.check_cancel()
            yield item
            n += 1
            self.progress(n, total)


class Parameters(Mapping[str, object]):
    """What a node gets for an input annotated ``plexure.Parameters``: the values
    of the parameters its result depends on, by the label the inputs show them
    under. It is read only.

    >>> Parameters({"n": 3})
    {'n': 3}
    """

    def __init__(self, values: Mapping[str, object] | None = None) -> None:
        self._values = dict(values or {})

    def __getitem__(self, key: str) -> object:
        return self._values[key]

    def __iter__(self) -> Iterator[str]:
        return iter(self._values)

    def __len__(self) -> int:
        return len(self._values)

    def __repr__(self) -> str:
        return repr(self._values)
