"""The worker of the web UI that computes pyodide nodes, inside Pyodide in a web
worker of the browser (see ``plexure-web/pyodide_worker.js``).

It is the same as the one of :mod:`plexure._worker`, with requests and events passed
as calls instead of lines. Pyodide has no threads, so it does everything right away,
one request at a time.
"""

import json
import os
import sys
from pathlib import Path

from plexure._worker import Worker


class BrowserWorker(Worker):
    def __init__(self, post) -> None:
        super().__init__(None)
        self.post = post

    def send(self, event: dict) -> None:
        self.post(json.dumps(event))

    def spawn(self, target, *args) -> None:
        target(*args)


def start(post, script: str):
    """Imports ``script``; events are given to ``post``, as lines of the protocol.
    Returns what to give requests to."""
    # As in the process of the worker.
    os.environ["PLEXURE_WORKER"] = "1"
    os.environ["MPLBACKEND"] = "Agg"
    path = Path(script).resolve()
    sys.argv = [str(path)]
    worker = BrowserWorker(post)
    worker.load(path)
    return lambda line: worker.handle(json.loads(line))
