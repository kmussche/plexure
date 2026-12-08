"""``transform``: a small function applied to what an input is bound to."""

from __future__ import annotations

import ast
import linecache
import types
from collections.abc import Callable
from typing import TYPE_CHECKING, Any

from ._plexure import Transform

if TYPE_CHECKING:
    from ._plexure import Conditional, Node, Override, Parameter, _Query

# What the graph says of a function, at most.
MAX_TEXT = 60


def transform(
    source: Node[..., Any] | Parameter[Any] | _Query | Conditional | Override,
    function: Callable[[Any], object],
) -> Transform:
    """What ``source`` gives, passed through ``function``, to bind an input to:
    ``@bind(count=transform(table, lambda df: df.height))``.

    ``source`` is a node, a Parameter, a node returning one, ``query(node)``,
    :func:`conditional` or :func:`override`. The function runs in every run of the node, just before
    it is called, and only when the input is given something; the input's
    annotation is of what it returns. Keep it cheap: its result is not cached.
    """
    return Transform(source, function, _text(function))


def _text(function: Callable[..., object]) -> str:
    """The name of ``function``, or the source of a lambda, shortened."""
    name = getattr(function, "__qualname__", None) or getattr(
        function, "__name__", None
    )
    if not isinstance(name, str):
        name = type(function).__qualname__
    if isinstance(function, types.FunctionType) and name.endswith("<lambda>"):
        name = _lambda_source(function) or "lambda"
    name = " ".join(name.split())
    if len(name) > MAX_TEXT:
        name = name[: MAX_TEXT - 1] + "…"
    return name


def _lambda_source(function: types.FunctionType) -> str | None:
    """The source of a lambda, if it can be found unambiguously."""
    try:
        code = function.__code__
        source = "".join(linecache.getlines(code.co_filename))
        tree = ast.parse(source)
        count = code.co_argcount + code.co_kwonlyargcount
        names = list(code.co_varnames[:count])
        found = [
            node
            for node in ast.walk(tree)
            if isinstance(node, ast.Lambda)
            and node.lineno == code.co_firstlineno
            and [a.arg for a in _arguments(node.args)] == names
        ]
        if len(found) != 1:
            return None
        return ast.get_source_segment(source, found[0])
    except Exception:
        return None


def _arguments(arguments: ast.arguments) -> list[ast.arg]:
    """In the order of ``co_varnames``, without ``*args`` and ``**kwargs``."""
    return [*arguments.posonlyargs, *arguments.args, *arguments.kwonlyargs]
