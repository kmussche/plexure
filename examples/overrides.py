"""Overrides: an input takes a node as if some parameters had other values.

`error` compares `series` with the user's `method` to `series` computed with
`method` set to "exact": the graph view shows the input as
`exact: float · method=exact`, and `method` affects `error` through `approximate`
only. Set `method` to "exact" yourself and `series` is not computed again: it is
the result the override had, the same node with the same values (`persist` finds
it again after a restart too).

`gap` overrides two parameters at once, and an implicit one is named
`node.input`.

Run `python examples/overrides.py` to open it in the native UI, or
`python examples/overrides.py --web` to serve it in the web UI.
"""

import sys
from typing import Literal

import plexure
from plexure import Parameter, bind, node, override

method = Parameter[Literal["fast", "exact"]]("method", default="fast")
terms = Parameter[int]("terms", min=1, max=100_000, default=100)


@node(persist=True, version="1")
@bind(method=method, terms=terms)
def series(method: Literal["fast", "exact"], terms: int, power: int = 2) -> float:
    """The sum of 1 / k^power: "exact" takes a hundred times the terms."""
    count = terms * 100 if method == "exact" else terms
    return sum(1 / k**power for k in range(1, count + 1))


@node()
@bind(exact=override(series, method="exact"), approximate=series)
def error(exact: float, approximate: float) -> float:
    """How far the user's method is from the exact one."""
    return abs(exact - approximate)


@node()
@bind(
    squares=override(series, method="exact", terms=1_000),
    cubes=override(series, method="exact", terms=1_000, **{"series.power": 3}),
)
def gap(squares: float, cubes: float) -> float:
    """Two settings of `series`, whatever the user's: neither `method` nor
    `terms` affects it."""
    return squares - cubes


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
