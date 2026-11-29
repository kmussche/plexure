"""Parameters with limits and choices, also ones defined by nodes from data.

Run `python examples/parameters.py` to open it in the native UI, or
`python examples/parameters.py --web` to serve it in the web UI.

Change some values: the Runs tab lists what ran, with the values it ran with. "↺ Reset"
above the inputs restores the defaults, and "Parameter nodes" above the outputs hides the
rows of `threshold`, `pick` and `sample`.
"""

import sys

import plexure
from plexure import Parameter, bind, node

count = Parameter(int, name="count", min=1, max=200, step=10, default=50)
title = Parameter(str, name="title", min_length=1, max_length=20, default="powers")
# Choices as a list: the values are what is shown.
power = Parameter(int, name="power", choices=[1, 2, 3], default=2)
# Choices as a dict: the keys are shown, the function gets the value.
scale = Parameter(
    float, name="scale", choices={"Small": 0.1, "Normal": 1.0}, default=1.0
)


@node()
@bind(n=count, exponent=power, factor=scale)
def values(n: int, exponent: int, factor: float) -> list:
    return [factor * i**exponent for i in range(n)]


@node()
@bind(data=values)
def threshold(data: list) -> Parameter[float]:
    "What can be entered depends on the data"
    top = max(data)
    return Parameter(float, min=0.0, max=top, step=top / 20, default=top / 2)


@node()
@bind(data=values)
def pick(data: list) -> Parameter[float]:
    "So can the choices, here a dict"
    return Parameter(
        float, choices={"first": data[0], "last": data[-1]}, default=data[-1]
    )


@node()
@bind(data=values)
def sample(data: list) -> Parameter[float]:
    "Or a list of choices, taken from the data"
    return Parameter(float, choices=data[:: max(1, len(data) // 5)], default=data[0])


@node()
@bind(data=values, least=threshold, name=title)
def above(data: list, least: float, name: str) -> str:
    "Gets the value entered for threshold"
    return f"{name}: {sum(v >= least for v in data)} of {len(data)}"


@node()
@bind(first=pick, second=sample)
def chosen(first: float, second: float) -> float:
    return first - second


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
