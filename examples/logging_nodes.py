"""Logging per node: the Logging tab follows the node selected in the graph.

Run `plexure web examples/logging_nodes.py`, then:

1. Open the Logging tab (📜, in the View menu). It shows every record.
2. Click `solve` in the graph: the bar shows `node: solve ×` and only its records.
3. Tick "upstream" to see what `load` and `clean` logged too.
4. Make a second scope in Control with another `scale`: "this scope" keeps only the records
   of the runs the selected scope shows.
5. Press × on the chip, or untick "Follow selection", to see everything again.

It needs nothing besides Plexure.
"""

import logging
import sys

import plexure
from plexure import bind, node

log = logging.getLogger(__name__)


@node()
def load(rows: int = 100) -> list[float]:
    log.info("loading %d rows", rows)
    return [float(i) for i in range(rows)]


@node()
@bind(data=load)
def clean(data: list[float], scale: float = 1.0) -> list[float]:
    log.info("scaling by %s", scale)
    if scale == 0:
        log.warning("a scale of zero empties the data")
    return [x * scale for x in data]


@node()
@bind(data=clean)
def solve(data: list[float]) -> float:
    log.info("summing %d values", len(data))
    return sum(data)


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
