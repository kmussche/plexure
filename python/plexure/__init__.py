"""plexure: structure Python code as a parameterized compute graph.

Decorate functions with :func:`node`, connect them with :func:`bind` (also to one
of several sources, with :func:`conditional`, or to all
stored results of one, with :func:`query`), set parameters by selecting rows with
:func:`select` or from callbacks of plots with :func:`setter`, let long
computations report :func:`progress` and be told to :func:`cancel` (the inputs of
these are annotated :class:`SetValue`, :class:`SetProgress` and
:class:`ShouldStop`), show arrays
with :func:`image`, have the user enter :func:`metadata` about them (draw on them)
and :func:`query` what was saved,
choose how plots are drawn with :func:`plot`, and :func:`display` values from
inside a node while debugging, then run
``plexure ui FILE.py`` or ``plexure web FILE.py``.

The user documentation is the file ``guide.md`` next to this module; ``plexure docs``
prints it, and the UI has it under Help.
"""

import json as _json
import os as _os
import subprocess as _subprocess
import sys as _sys

from ._display import display
from ._image import Image
from ._plexure import (
    Node,
    Parameter,
    add,
    bind,
    cancel,
    clear_graph,
    conditional,
    graph_json,
    image,
    metadata,
    node,
    plot,
    progress,
    query,
    select,
    setter,
    version,
    view,
)
from ._shapes import Point, Polygon, Rectangle
from ._types import SetProgress, SetValue, ShouldStop

__version__ = version()
__all__ = [
    "Image",
    "Node",
    "Parameter",
    "Point",
    "Polygon",
    "Rectangle",
    "SetProgress",
    "SetValue",
    "ShouldStop",
    "__version__",
    "add",
    "bind",
    "cancel",
    "clear_graph",
    "conditional",
    "display",
    "graph",
    "image",
    "metadata",
    "node",
    "plot",
    "progress",
    "query",
    "select",
    "setter",
    "show",
    "version",
    "view",
]


def graph() -> dict:
    """The global compute graph as plain data (``nodes`` and ``parameters``)."""
    return _json.loads(graph_json())


def show(*, web: bool = False, port: int = 8080) -> None:
    """Show the compute graph of the running script; blocks until the UI is closed.

    Opens the native UI, or with ``web=True`` serves the web UI on ``port`` until
    interrupted. Plexure imports the script again in its own Python process (so code
    under ``if __name__ == "__main__":`` is skipped there), which means this only
    works when called from a script file, not from a REPL or notebook. Needs the
    bundled ``plexure`` executable (installed from a wheel).
    """
    from ._cli import BINARY

    # Set while plexure imports the script: an unguarded show() must not recurse.
    if _os.environ.get("PLEXURE_WORKER"):
        return
    script = getattr(_sys.modules.get("__main__"), "__file__", None)
    if script is None:
        raise RuntimeError("plexure.show() can only be called from a script file")
    if not BINARY.is_file():
        raise RuntimeError(
            "the native plexure executable is not bundled in this installation"
        )
    command = [str(BINARY), "web", "--port", str(port)] if web else [str(BINARY), "ui"]
    env = {**_os.environ, "PLEXURE_PYTHON": _sys.executable}
    try:
        _subprocess.run([*command, script], check=True, env=env)
    except KeyboardInterrupt:
        pass
