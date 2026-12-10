"""A heavy graph: at most two nodes are computed at a time, what you look at first.

Run `python examples/many_runs.py` to open it in the native UI, or
`python examples/many_runs.py --web` to serve it in the web UI. Then:

1. Three chains of slow nodes (`a1`..`a3`, `b1`..`b3`, `c1`, `c2`) end in
   `overview`. They start together, but only two run at once: the Runs tab and
   the row of a waiting node say "waiting for a place". The Session settings
   (⚙ in the toolbar) have "Runs at once", also `plexure web --max-runs 4`.
2. Open the value of `c2` (🔍), and drag its tab beside the value of `a3`, so
   that both are in front. Change `seconds`: everything computes again, but the
   nodes `c2` and `a3` need come first, then the others.
3. Click the graph's tab to bring it in front of the values: they are now behind
   it, and what the graph shows (every node) comes in the order of the graph.
4. Runs underway are never stopped to make room: only what waits is ordered.

It needs nothing besides Plexure.
"""

import sys
import time

import plexure
from plexure import Parameter, bind, node

seconds = Parameter[float]("seconds", default=0.4)


def work(name: str, taken: float, delay: float) -> dict:
    time.sleep(delay)
    return {"node": name, "from": taken}


@node()
@bind(delay=seconds)
def a1(delay: float) -> dict:
    return work("a1", 0.0, delay)


@node()
@bind(taken=a1, delay=seconds)
def a2(taken: dict, delay: float) -> dict:
    return work("a2", taken["from"] + 1, delay)


@node()
@bind(taken=a2, delay=seconds)
def a3(taken: dict, delay: float) -> dict:
    return work("a3", taken["from"] + 1, delay)


@node()
@bind(delay=seconds)
def b1(delay: float) -> dict:
    return work("b1", 0.0, delay)


@node()
@bind(taken=b1, delay=seconds)
def b2(taken: dict, delay: float) -> dict:
    return work("b2", taken["from"] + 1, delay)


@node()
@bind(taken=b2, delay=seconds)
def b3(taken: dict, delay: float) -> dict:
    return work("b3", taken["from"] + 1, delay)


@node()
@bind(delay=seconds)
def c1(delay: float) -> dict:
    return work("c1", 0.0, delay)


@node()
@bind(taken=c1, delay=seconds)
def c2(taken: dict, delay: float) -> dict:
    return work("c2", taken["from"] + 1, delay)


@node()
@bind(a=a3, b=b3, c=c2)
def overview(a: dict, b: dict, c: dict) -> dict:
    """What the chains came to."""
    return {"a": a["from"], "b": b["from"], "c": c["from"]}


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
