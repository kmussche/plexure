"""What is computed again, and when.

A node's result is taken to follow from what the node takes. Say so where it
does not: `plexure.file` binds a file a node reads, and `pure=False` marks a
node which would return something else another time.

    plexure web examples/reloading.py

Choose "Reload automatically" in the session settings (⚙) and save this file:

1. `lines` reads a file, here this one, and is computed again as it changes,
   also without a reload.
2. `started` reads the clock, so it is computed anew on every reload.
3. A comment or a docstring changed is not a change of a node's code.
"""

import datetime
import pathlib

import plexure

source = plexure.file(__file__)


@plexure.node()
@plexure.bind(path=source)
def lines(path: pathlib.Path) -> int:
    return len(path.read_text().splitlines())


@plexure.node(pure=False)
def started() -> str:
    return datetime.datetime.now().isoformat(timespec="seconds")


@plexure.node()
@plexure.bind(count=lines, at=started)
def summary(count: int, at: str) -> str:
    return f"{count} lines, computed at {at}"
