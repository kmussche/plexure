""":func:`plexure.track_file`: says which files a node reads."""

import os
import stat
import sys
import threading
from pathlib import Path

# What the node a thread computes says it reads, as `files`: those which are watched and
# those which are not, each by absolute path with what told the file apart when it said
# so first. Set by the worker for each run (`new_files`).
current = threading.local()


def new_files() -> dict[str, dict[str, str | None]]:
    """As ``Files`` in ``plexure-core/src/protocol.rs``."""
    return {"watched": {}, "unwatched": {}}


def stamp(path: str) -> str | None:
    """Tells what is at ``path`` apart from what was there before; ``None`` if
    nothing is. As the session makes them (``DiskStamps``)."""
    try:
        found = os.stat(path)
    except (OSError, ValueError):
        return None
    if found.st_mtime_ns < 0:
        return None
    if stat.S_ISREG(found.st_mode):
        return f"{found.st_mtime_ns}:{found.st_size}"
    if stat.S_ISDIR(found.st_mode):
        return f"dir:{found.st_mtime_ns}"
    return None


def track_file(path: str | os.PathLike[str], *, watch: bool = True) -> Path:
    """Says that the node being computed reads the file at ``path``, and returns the
    path: ``pl.read_csv(plexure.track_file("rates.csv"))``.

    Call it in the body of a node, just before reading the file. The node, and
    what takes from it, is then computed again when the file changes, and what is
    kept of its results is used only while the file is as it was. A file which is
    not there may be named too: the node is computed again once it is. Of a
    directory, only that entries are added or removed is seen, not that files in it
    change.

    With ``watch=False`` a change computes nothing by itself: results stay, marked as
    outdated, until "Recompute" or anything else computes them again. What is kept is
    still not used once the file changed. That is for a file which is written to all
    the time, such as a log, or a node which takes long.

    A file the user is to choose is a ``Parameter[pathlib.Path]()`` instead, which
    Plexure looks at without being told. Relative paths are relative to where
    Plexure was started.

    Only the thread which calls the node is listened to, not threads or processes
    which the node starts. Outside a node this only returns the path.
    """
    files = getattr(current, "files", None)
    # In a browser, there are none of the user's files.
    if files is not None and sys.platform != "emscripten":
        absolute = os.path.abspath(os.fspath(path))
        watched, unwatched = files["watched"], files["unwatched"]
        if absolute not in watched:
            found = unwatched[absolute] if absolute in unwatched else stamp(absolute)
            if watch:
                unwatched.pop(absolute, None)
                watched[absolute] = found
            else:
                unwatched[absolute] = found
    return Path(path)
