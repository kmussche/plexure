""":func:`plexure.display`: shows a value from inside a node."""

import threading
from typing import TypeVar

T = TypeVar("T")

# What the node a thread computes collects, as `displays`: set by the worker while
# debug display is on for that node, which is the only time anything is kept.
current = threading.local()


def display(value: T, label: str | None = None) -> T:
    """Shows ``value`` in Plexure while a node computes, under "Debug" in the
    "Inputs & Outputs" window. Call it anywhere in the body of a node function, with
    anything Plexure can show as a result (data frames, arrays, images, figures,
    structures and plain values).

    ``label`` names it, and may describe it. Showing
    another value under the same label replaces the first, so a loop can display
    how something develops; without one, each call gets a name of its own. At most
    25 things are kept per node run, the first ones.

    Nothing is kept unless debug display is on for the node (its menu in the
    "Inputs & Outputs" window), and nothing is when the node is not run by plexure:
    then this only returns ``value``. Turning debug display on makes the node run
    again, and while it is on its results are not taken from the cache or the
    database. What is displayed is not stored: it is gone after a reload.

    An array is shown as an image if the ``@image`` of the node has as many axes as
    the array has; otherwise as a data frame (one or two axes) or as text. For an
    image of any other array or a PIL image, pass a :class:`plexure.Image`.

    Returns ``value``, so that it can be displayed in the middle of an expression.
    """
    if label is not None and not isinstance(label, str):
        raise TypeError(f"label must be a string, not {type(label).__name__}")
    displays = getattr(current, "displays", None)
    if displays is not None:
        displays.add(value, label)
    return value
