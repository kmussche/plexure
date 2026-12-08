"""Keeping results: the same slow computation without, with a memory cache and
with a database.

Run `python examples/caching.py` to open it in the native UI, or
`python examples/caching.py --web` to serve it in the web UI. Then:

1. Wait for all three results, and change `n`: all take a while again.
2. Change `n` back: `cached` and `persisted` are there at once, `uncached` is not.
3. "⟳ Reload", or close Plexure and start it again: only `persisted` is there at
   once, as the memory cache is emptied.

In the graph, the headers of `cached` and `persisted` have a ⚡ or 🗄, strong when the
result shown came from there, and a dot once there is a result.

Hovering ℹ in the output table says whether a result was computed or came from the
cache or the database. 🔄 computes a node again, and 🗑 removes what is stored of it.
"""

import sys
import time

import plexure
from plexure import Parameter, bind, node

# How long the pretend computation takes.
SECONDS = 3

# The database needs explicit parameters to have a name.
n = Parameter[int]("n")


def slow_square(n: int) -> str:
    time.sleep(SECONDS)
    # The time shows whether this is an old result. Real results should only
    # depend on the parameters, else a stored one may not be what is expected.
    return f"{n}² = {n * n}, computed at {time.strftime('%H:%M:%S')}"


@node()
@bind(n=n)
def uncached(n: int = 3) -> str:
    "Computed every time"
    return slow_square(n)


@node(cache=True)
@bind(n=n)
def cached(n: int = 3) -> str:
    "Every result kept in memory"
    return slow_square(n)


# Change the version whenever the node would return something else for the same n.
@node(cache=True, persist=True, version="1")
@bind(n=n)
def persisted(n: int = 3) -> str:
    "Kept in memory and in a database, also across restarts"
    return slow_square(n)


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
