"""The worker half of plugins (see ``docs/plugins.md``): what the worker asks of a
plugin such as ``plexure.ext.gstreamer``, which the core of Plexure knows nothing
of. A plugin is a module ``plexure.ext.NAME`` with a function ``plugin()`` which
returns a :class:`WorkerPlugin`; the worker imports it when the graph has a node
shown with it, or when a request names it."""

import importlib
from typing import Any, NamedTuple


class Described(NamedTuple):
    """What a plugin says of the result of a node."""

    #: Goes into ``Output.plugin[name]``, as JSON.
    entry: dict
    #: Kept by the plugin for the run, once there is one (see ``keep``).
    kept: Any = None
    #: Replaces the text of the result, if set.
    text: str | None = None
    #: What draws the result as the frames of an interactive plot: it has
    #: ``info`` and ``interact(query)`` (see ``plexure-core/src/interact.rs``).
    frames: Any = None


class Reply(NamedTuple):
    """The answer to a request: JSON, and bytes which follow it."""

    content: Any
    data: bytes = b""


class WorkerPlugin:
    """What the worker calls. All methods have a default which does nothing."""

    #: The name which the Rust half and the graph have for it.
    name: str = ""
    #: Whether requests are answered on a thread of their own, as when they take
    #: a while.
    threaded: bool = True
    #: The worker, which has the names of nodes and the theme.
    worker: Any = None

    def describe(self, node: int, result: Any) -> Described:
        """What is said of ``result``, which ``node`` returned. Raising is not a
        failure of the computation: the message is shown in its place."""
        return Described({})

    def mismatch(self, node: int, result: Any) -> bool:
        """Whether ``result`` is not what the node is annotated to return."""
        return False

    def keep(self, node: int, run: int, kept: Any) -> None:
        """Takes what ``describe`` kept, for the ``run`` which made the result."""

    def handle(self, what: str, payload: Any) -> Reply:
        """Does what a view asks. Raising answers with the message."""
        raise LookupError(f"plugin {self.name} does not know {what}")

    def forget(self, run: int) -> None:
        """The engine dropped the result of ``run``."""

    def shutdown(self) -> None:
        """The worker is about to end."""


def load(name: str) -> WorkerPlugin:
    """The plugin of this name, imported."""
    module = importlib.import_module(f"plexure.ext.{name}")
    plugin: WorkerPlugin = module.plugin()
    plugin.name = name
    return plugin
