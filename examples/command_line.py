"""A graph to work with from the command line, as an AI agent does.

```sh
plexure start examples/command_line.py   # in the background
plexure set samples=1000 scale=2.5
plexure show summary
plexure show slow_square                 # lazy: only computed when asked for
plexure status
plexure stop
```
"""

import random
import statistics
import time

from plexure import Parameter, bind, node

scale = Parameter[float]("scale", min=0, default=1.0)


@node()
def values(samples: int = 100, seed: int = 0) -> list:
    "Normally distributed numbers"
    generator = random.Random(seed)
    return [generator.gauss(0.0, 1.0) for _ in range(samples)]


@node()
@bind(items=values, factor=scale)
def summary(items: list, factor: float) -> dict:
    "Mean and standard deviation of the scaled numbers"
    scaled = [factor * item for item in items]
    return {"mean": statistics.fmean(scaled), "std": statistics.pstdev(scaled)}


@node(lazy=True)
@bind(factor=scale)
def slow_square(factor: float, seconds: float = 2.0) -> float:
    "Takes a while, so that `--timeout` and `plexure wait` have something to do"
    time.sleep(seconds)
    return factor**2
