from collections.abc import Callable
from typing import Any, Generic, ParamSpec, TypeVar

P = ParamSpec("P")
R = TypeVar("R")

def version() -> str:
    """Return the plexure version."""

def add(a: int, b: int) -> int:
    """Add two integers (placeholder)."""

class Parameter:
    """An explicit parameter; one value is shared by every input bound to it."""

    name: str | None
    @property
    def type(self) -> str: ...
    def __init__(self, ty: Any, name: str | None = None) -> None: ...

class Node(Generic[P, R]):
    """A node of the compute graph. Calling it calls the decorated function."""

    name: str
    @property
    def func(self) -> Callable[P, R]: ...
    def __call__(self, *args: P.args, **kwargs: P.kwargs) -> R: ...

class _BoundFunction(Generic[P, R]):
    def __call__(self, *args: P.args, **kwargs: P.kwargs) -> R: ...

class _Bind:
    def __call__(self, target: Callable[P, R]) -> _BoundFunction[P, R]: ...

class _NodeDecorator:
    def __call__(self, target: Callable[P, R]) -> Node[P, R]: ...

def node() -> _NodeDecorator:
    """Turn a function into a node of the global compute graph."""

def bind(**bindings: Node[..., Any] | Parameter) -> _Bind:
    """Bind inputs of a function to other nodes or explicit parameters.

    Apply below ``@node()``.
    """

def graph_json() -> str:
    """The global compute graph as a JSON document."""

def clear_graph() -> None:
    """Remove everything from the global compute graph."""

def node_functions() -> list[Callable[..., Any]]:
    """The node functions of the global graph, in node order (used by the worker)."""
