"""`plexure.Parameters`: a node is given the values of every parameter its result
depends on, without declaring each.

`report` takes `params`, a read-only mapping by the label the inputs show. It has
`method` and `terms` (those of `series`, upstream) and `scale`, its own. Through
`exact`, which overrides `method`, it shows the overridden value. Nothing is bound:
an input annotated `plexure.Parameters` is found by its annotation.

Run `python examples/parameters_mapping.py` to open it in the native UI, or
`python examples/parameters_mapping.py --web` to serve it in the web UI.
"""

import sys
from typing import Literal

import plexure
from plexure import Parameter, Parameters, bind, node, override

method = Parameter[Literal["fast", "exact"]]("method", default="fast")
terms = Parameter[int]("terms", min=1, max=100_000, default=100)


@node()
@bind(method=method, terms=terms)
def series(method: Literal["fast", "exact"], terms: int) -> float:
    """The sum of 1 / k^2: "exact" takes a hundred times the terms."""
    count = terms * 100 if method == "exact" else terms
    return sum(1 / k**2 for k in range(1, count + 1))


@node()
@bind(series=series)
def report(series: float, params: Parameters, scale: float = 1.0) -> str:
    """The result with the parameters it was computed from."""
    shown = ", ".join(f"{k}={v}" for k, v in params.items())
    return f"{series * scale:.6f} ({shown})"


@node()
@bind(series=series)
def plain(series: float, params: Parameters) -> str:
    """All the parameters of `series` and none of its own."""
    return ", ".join(f"{k}={v}" for k, v in params.items())


@node()
@bind(series=override(series, method="exact"))
def exact(series: float, params: Parameters) -> str:
    """`method` is "exact" whatever the user chose."""
    return ", ".join(f"{k}={v}" for k, v in params.items())


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
