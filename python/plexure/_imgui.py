""":class:`ImGui`, what a node returns to be shown as a Dear ImGui view."""

from collections.abc import Callable
from dataclasses import dataclass


@dataclass(frozen=True)
class ImGui:
    """A view drawn with Dear ImGui (needs ``imgui-bundle`` and ``numpy``).
    Experimental.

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
