"""plexure: structure Python code as a parameterized compute graph."""

import json as _json
import os as _os
import subprocess as _subprocess
import tempfile as _tempfile
from pathlib import Path as _Path

from ._plexure import (
    Node,
    Parameter,
    add,
    bind,
    clear_graph,
    graph_json,
    node,
    version,
)

__version__ = version()
__all__ = [
    "Node",
    "Parameter",
    "__version__",
    "add",
    "bind",
    "clear_graph",
    "graph",
    "node",
    "save_graph",
    "show",
    "version",
]


def graph() -> dict:
    """The global compute graph as plain data (``nodes`` and ``parameters``)."""
    return _json.loads(graph_json())


def save_graph(path: "str | _os.PathLike[str]") -> None:
    """Write the global compute graph to ``path`` as JSON, for ``plexure ui/web``."""
    _Path(path).write_text(graph_json())


def show(*, web: bool = False, port: int = 8080) -> None:
    """Visualize the global compute graph; blocks until the UI is closed.

    Opens the native UI, or with ``web=True`` serves the web UI on ``port`` until
    interrupted. Needs the bundled ``plexure`` executable (installed from a wheel).
    """
    from ._cli import BINARY

    if not BINARY.is_file():
        raise RuntimeError(
            "the native plexure executable is not bundled in this installation"
        )
    with _tempfile.TemporaryDirectory() as tmp:
        path = _Path(tmp) / "graph.json"
        save_graph(path)
        command = [str(BINARY), "web", "--port", str(port)] if web else [str(BINARY), "ui"]
        try:
            _subprocess.run([*command, str(path)], check=True)
        except KeyboardInterrupt:
            pass
