"""Views drawn with Dear ImGui as results of nodes (a plugin): :class:`ImGui` is
what a node returns, and the worker draws it without a window (see
``plexure-imgui``). ``imgui-bundle`` is imported only once there is one: it is
optional.
"""

from collections.abc import Callable
from dataclasses import dataclass
from typing import Any

from plexure._plugin import Described, WorkerPlugin

__all__ = ["ImGui", "plugin"]


@dataclass(frozen=True)
class ImGui:
    """A view drawn with Dear ImGui (needs ``imgui-bundle`` and ``numpy``).

    ``draw`` makes the widgets of one frame with ``imgui_bundle.imgui`` (and
    ``implot``) and is called whenever the user does something with the view, in
    a window filling it. It does not begin or run an application. Keep the node
    stateless: ``draw`` is replaced whenever the node runs again, so what should
    last belongs in parameters (see :func:`plexure.setter`).

    With ``fps`` the view is also drawn that often while it is open, for what
    moves on its own.
    """

    draw: Callable[[], object]
    fps: float | None = None


class Imgui(WorkerPlugin):
    def __init__(self) -> None:
        # One context per node, kept across its runs: a widget being dragged stays so.
        self.contexts: dict = {}

    def mismatch(self, node: int, result: Any) -> bool:
        return not isinstance(result, ImGui)

    def describe(self, node: int, result: Any) -> Described:
        # Importing it imports imgui_bundle, which is optional.
        from plexure.ext.imgui import _view

        if not isinstance(result, ImGui):
            raise TypeError(f"not an ImGui view: {type(result).__qualname__}")
        name = self.worker.names[node]
        context = self.contexts.get(name)
        if context is None:
            context = self.contexts[name] = _view.Context()
        view = _view.View(context, result, name, self.worker.theme.dark)
        return Described({}, text="ImGui view", frames=view)


def plugin() -> WorkerPlugin:
    return Imgui()
