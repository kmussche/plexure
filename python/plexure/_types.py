"""Types of the functions nodes are given, to annotate their inputs with."""

from collections.abc import Callable
from typing import Protocol, TypeVar

_T = TypeVar("_T")


class SetProgress(Protocol):
    """What ``progress()`` gives a node: ``set_progress(n, total)``, where ``n`` is
    the amount done so far and ``total``, if known, the amount there is to do."""

    def __call__(self, n: float, total: float | None = None) -> None: ...


# What ``cancel()`` gives a node: ``True`` once the node is to stop.
ShouldStop = Callable[[], bool]

# What ``setter(parameter)`` gives a node, ``SetValue[int]`` for an ``int``
# parameter: it sets the parameter, ``None`` unsets it.
SetValue = Callable[[_T | None], None]
