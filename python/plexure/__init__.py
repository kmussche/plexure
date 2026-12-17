"""Plexure: structure Python code as a parameterized compute graph.

Decorate functions with :func:`node` (in a file which calls :func:`library` to be used elsewhere, with
``node.with_inputs``), connect them with :func:`bind` (also to one
of several sources, with :func:`conditional`, to all
stored results of one, with :func:`query`, or to what a small function makes of
a source, with :func:`transform`, or to a node computed with some parameters
set otherwise, with :func:`override`), set parameters by selecting rows with
:func:`select` or from callbacks of plots with :func:`setter`, let long
computations report progress and be told to stop (inputs annotated :class:`Run`,
or :class:`SetProgress` and :class:`ShouldStop`; those of :func:`setter` are
annotated :class:`SetValue`), show arrays
with :func:`image`, have the user enter :func:`metadata` about them (draw on them)
and :func:`query` what was saved,
choose how plots are drawn with :func:`plot`, :func:`display` values from
inside a node while debugging, and declare jobs with :func:`job`, which compute (and
write the pictures of) nodes for many values of their parameters, then run
``plexure ui FILE.py`` or ``plexure web FILE.py``.

The user documentation is the file ``guide.md`` next to this module; ``plexure docs``
prints it, and the UI has it under Help.
"""

import json as _json
import os as _os
import pathlib as _pathlib
import subprocess as _subprocess
import sys as _sys

from ._display import display
from ._image import Image
from ._plexure import (
    ALL,
    RECENT,
    AxisValues,
    Export,
    Input,
    Node,
    Override,
    Parameter,
    Range,
    Transform,
    add,
    bind,
    clear_graph,
    conditional,
    graph_json,
    image,
    job,
    jobs_json,
    library,
    metadata,
    node,
    override,
    plot,
    query,
    select,
    setter,
    version,
    view,
)
from ._shapes import Point, Polygon, Rectangle
from ._transform import transform
from ._types import Cancelled, Parameters, Run, SetProgress, SetValue, ShouldStop

__version__ = version()
__all__ = [
    "ALL",
    "RECENT",
    "AxisValues",
    "Cancelled",
    "Export",
    "Image",
    "Input",
    "Node",
    "Override",
    "Parameter",
    "Parameters",
    "Point",
    "Polygon",
    "Range",
    "Rectangle",
    "Run",
    "SetProgress",
    "SetValue",
    "ShouldStop",
    "Transform",
    "__version__",
    "add",
    "bind",
    "clear_graph",
    "conditional",
    "display",
    "file",
    "graph",
    "image",
    "job",
    "jobs",
    "library",
    "metadata",
    "node",
    "override",
    "plot",
    "query",
    "select",
    "setter",
    "show",
    "transform",
    "version",
    "view",
]


def file(path: str | _os.PathLike[str]) -> Parameter[_pathlib.Path]:
    """A file a node reads: ``bind(path=plexure.file("data.csv"))``.

    It is a :class:`Parameter` of type ``pathlib.Path`` called after the file, with
    it as its default, so it can be pointed at another file. The node is computed
    again when the file changes, as for every ``pathlib.Path`` which names one.
    Relative paths are relative to where Plexure was started. For several nodes
    reading one file, call this once and bind them all to what it returns.
    """
    return Parameter[_pathlib.Path](
        _os.fspath(path), default=_pathlib.Path(path), path_type="file"
    )


def graph() -> dict:
    """The global compute graph as plain data (``nodes`` and ``parameters``)."""
    return _json.loads(graph_json())


def jobs() -> list[dict]:
    """The jobs the script declared with :func:`job`, as plain data: each is
    ``{"job": {...}, "problems": [...]}``, the problems being what is wrong with it."""
    return _json.loads(jobs_json())


def show(*, web: bool = False, port: int = 8080) -> None:
    """Show the compute graph of the running script; blocks until the UI is closed.

    Opens the native UI, or with ``web=True`` serves the web UI on ``port`` until
    interrupted. Plexure imports the script again in its own Python process (so code
    under ``if __name__ == "__main__":`` is skipped there), which means this only
    works when called from a script file, not from a REPL or notebook. Needs the
    bundled ``plexure`` executable (installed from a wheel).
    """
    from ._cli import BINARY

    # Set while Plexure imports the script: an unguarded show() must not recurse.
    if _os.environ.get("PLEXURE_WORKER"):
        return
    script = getattr(_sys.modules.get("__main__"), "__file__", None)
    if script is None:
        raise RuntimeError("plexure.show() can only be called from a script file")
    if not BINARY.is_file():
        raise RuntimeError(
            "the native Plexure executable is not bundled in this installation"
        )
    command = [str(BINARY), "web", "--port", str(port)] if web else [str(BINARY), "ui"]
    env = {**_os.environ, "PLEXURE_PYTHON": _sys.executable}
    try:
        _subprocess.run([*command, script], check=True, env=env)
    except KeyboardInterrupt:
        pass
