"""Conditional bindings: an input is fed by one of several sources, and only the
source in use is computed.

The parameters of the others do not count: change `exact_samples` while `method`
is "quick" and nothing is computed again (it is grayed in the list of parameters).

`pi` is also kept in the database (`persist`): results of both methods are found
again after a restart, and the parameters of the method which was not in use are
empty in their rows (see them in the output table of `pi`, or `plexure history pi`).

Run `python examples/conditional.py` to open it in the native UI, or
`python examples/conditional.py --web` to serve it in the web UI.
"""

import random
import sys
import time
from typing import Literal

import plexure
from plexure import Parameter, bind, conditional, node

method = Parameter[Literal["quick", "exact"]]("method", default="quick")
corrected = Parameter[bool]("corrected", default=False)
quick_samples = Parameter[int]("quick_samples", min=10, max=10_000, default=100)
exact_samples = Parameter[int](
    "exact_samples", min=1_000, max=1_000_000, default=200_000
)


def estimate_pi(samples: int) -> float:
    rng = random.Random(0)
    inside = sum(rng.random() ** 2 + rng.random() ** 2 <= 1 for _ in range(samples))
    return 4 * inside / samples


@node()
@bind(samples=quick_samples)
def quick(samples: int) -> float:
    "A rough estimate of pi"
    return estimate_pi(samples)


@node()
@bind(samples=exact_samples)
def exact(samples: int) -> float:
    "A better one, which takes a while: only computed when it is chosen"
    time.sleep(1)
    return estimate_pi(samples)


@node()
def correction() -> float:
    "Only taken where `corrected` is true"
    return 0.999


@node(persist=True, version="1")
@bind(
    estimate=conditional({"quick": quick, "exact": exact}, method),
    factor=conditional(correction, corrected),
)
def pi(estimate: float, factor: float | None) -> str:
    """A mapping chooses by the value of a parameter; with a bool, the source is
    given where it is true and else `None`."""
    return f"{estimate * (factor or 1.0):.5f}"


budget = Parameter[int]("budget", min=1, max=100, default=10)


@node()
@bind(seconds=budget)
def plan(seconds: int) -> Literal["quick", "exact"]:
    """What decides is a node: the branch taken is what its result is, so `plan` is
    computed first. Set `budget` to 50 or more for the exact one."""
    return "quick" if seconds < 50 else "exact"


@node()
@bind(estimate=conditional({"quick": quick, "exact": exact}, plan))
def planned(estimate: float) -> str:
    return f"{estimate:.5f}"


@node()
@bind(estimate=conditional([quick, exact, 3.0]))
def compared(estimate: float) -> str:
    """A list of options makes the input itself a parameter to choose from: nodes,
    Parameters and constants."""
    return f"{abs(estimate - 3.14159265):.5f} away from pi"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
