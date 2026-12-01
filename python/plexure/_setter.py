"""The functions ``setter(parameter)`` binds inputs to. A node calls them while a
user's event of its plot is handled; what they were given then goes back with the
picture (see :mod:`plexure._interact`)."""

import contextlib
import operator
import pathlib
import sys
import threading
from typing import Any

# What was set by the events being handled on this thread, by parameter.
_LOCAL = threading.local()


@contextlib.contextmanager
def handling(calls: dict):
    """While handling an event of the user, which may call setters: ``calls`` gets
    what they were given."""
    _LOCAL.calls = calls
    try:
        yield
    finally:
        _LOCAL.calls = None


def _plain(value: Any) -> Any:
    # Such as what indexing an array gives.
    numpy = sys.modules.get("numpy")
    if numpy is not None and isinstance(value, numpy.generic):
        return value.item()
    return value


class Setter:
    """Sets the parameter ``parameter`` of type ``ty``; ``choices`` and ``values``
    are the names and values of an enum, flag or ``Literal``."""

    def __init__(
        self, parameter: int, ty: str, choices: dict | None, values: list | None
    ) -> None:
        self.parameter = parameter
        self.ty = ty
        self.choices: Any = choices
        self.values: Any = values

    def __repr__(self) -> str:
        return f"<setter of a {self.ty} parameter>"

    def __call__(self, value: Any) -> None:
        calls = getattr(_LOCAL, "calls", None)
        if calls is None:
            raise RuntimeError(
                "a setter only works while handling a user's event of a plot, not "
                "while the node is computed, from timers or from other threads"
            )
        calls[self.parameter] = self.entered(value)

    def entered(self, value: Any) -> Any:
        """``value`` as it is sent (``CellValue``)."""
        value = _plain(value)
        if value is None:
            return None
        if self.choices is not None:
            return self.chosen(value)
        wrong = TypeError(
            f"this setter takes {self.ty} or None, not {type(value).__qualname__}"
        )
        if self.ty == "bool":
            if not isinstance(value, bool):
                raise wrong
            return value
        if isinstance(value, bool):
            raise wrong
        if self.ty == "pathlib.Path" and isinstance(value, pathlib.PurePath):
            value = str(value)
        if self.ty in ("str", "pathlib.Path"):
            if not isinstance(value, str):
                raise wrong
            return value.encode("utf-8", "backslashreplace").decode("utf-8")
        if self.ty == "int":
            try:
                number = operator.index(value)
            except TypeError:
                raise wrong from None
            # What JSON numbers cannot hold exactly is text.
            return number if -(2**63) <= number < 2**64 else str(number)
        if not isinstance(value, (int, float)):
            raise wrong
        number = float(value)
        return number if number - number == 0 else repr(number)

    def chosen(self, value: Any) -> str:
        """The name of a choice, or of flags those of its members."""
        names, values = self.choices["options"], self.values
        wrong = TypeError(f"{value!r} is not a value of {self.ty}")
        if self.choices.get("multiple"):
            if not values or type(value) is not type(values[0]):
                raise wrong
            chosen = [i for i, member in enumerate(values) if value & member == member]
            combined = type(value)(0)
            for i in chosen:
                combined |= values[i]
            if combined != value:
                raise wrong
            return "|".join(names[i] for i in chosen)
        for name, member in zip(names, values):
            # Told apart by type too: ``True`` is not the choice ``1``.
            if type(member) is type(value) and member == value:
                return name
        raise wrong
