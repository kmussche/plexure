"""The worker of the web UI that computes browser nodes, inside Pyodide in a web
worker of the browser (see ``plexure-web/pyodide_worker.js``).

It is the same as the one of :mod:`plexure._worker`, with requests and events passed
as calls instead of lines. Pyodide has no threads, so it does everything right away,
one request at a time.
"""

import ast
import contextlib
import importlib
import json
import os
import sys
from pathlib import Path

from plexure._worker import Worker, use_backend


class BrowserWorker(Worker):
    threads = False

    def __init__(self, post) -> None:
        super().__init__(None)
        self.post = post

    def send(self, event: dict, data: bytes = b"") -> None:
        if not data:
            self.post(self.encode(event))
        else:
            # As an array of JavaScript, which is passed on without copying it
            # again.
            from pyodide.ffi import to_js  # pyright: ignore[reportMissingImports]

            self.post(self.encode(event), to_js(data))
        self.sent(event)

    def spawn(self, target, *args) -> None:
        target(*args)


def _environment() -> None:
    # As in the process of the worker. Before importing anything: matplotlib reads
    # these when it is.
    os.environ["PLEXURE_WORKER"] = "1"
    use_backend()


def _imports(source: str) -> list[str]:
    """The modules ``source`` imports by absolute name, wherever it does."""
    names = []
    for statement in ast.walk(ast.parse(source)):
        if isinstance(statement, ast.Import):
            names.extend(alias.name for alias in statement.names)
        elif isinstance(statement, ast.ImportFrom) and statement.level == 0:
            names.append(statement.module)
    return names


def prepare(files: str) -> None:
    """Imports ahead of time the libraries which sources like ``files`` (JSON of an
    object, path to source) import, for a spare worker. Not the files themselves,
    and nothing with the name of one, which they would then not get."""
    _environment()
    sources = json.loads(files)
    local = {path.split("/")[0].removesuffix(".py") for path in sources}
    for source in sources.values():
        names = []
        with contextlib.suppress(SyntaxError, ValueError):
            names = _imports(source)
        for name in names:
            if name.split(".")[0] not in local:
                # Failing is for the import of the sources to report.
                with contextlib.suppress(BaseException):
                    importlib.import_module(name)


def start(post, script: str):
    """Imports ``script``; events are given to ``post``, as lines of the protocol.
    Returns what to give requests to."""
    _environment()
    path = Path(script).resolve()
    sys.argv = [str(path)]
    worker = BrowserWorker(post)
    worker.load(path)
    return lambda line: worker.handle(json.loads(line))
