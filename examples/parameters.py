"""Parameters with limits and choices, also ones defined by nodes from data.

Run `python examples/parameters.py` to open it in the native UI, or
`python examples/parameters.py --web` to serve it in the web UI.

Change some values: the Runs tab lists what ran, with the values it ran with. "↺ Reset"
above the inputs restores the defaults, and "Parameter nodes" above the outputs hides the
rows of `threshold`, `pick`, `sample` and `window`.

`window` returns `None` while there are fewer than 10 values: set `count` below 10 and
its parameter is grayed out, and `smoothed` gets `None` for it. What you entered comes
back with 10 values or more.

Hover a name in "Inputs & Outputs" for its documentation, written in Markdown; "Read
more…" in that of `values` shows all of it. In the file browser, hover a file for its
docstring.
"""

import sys

import plexure
from plexure import Parameter, bind, node

count = Parameter[int](
    "count",
    min=1,
    max=200,
    step=10,
    default=50,
    description="How many values to compute, see the node `values`.",
)
title = Parameter[str]("title", min_length=1, max_length=20, default="powers")
# Choices as a list: the values are what is shown.
power = Parameter[int]("power", choices=[1, 2, 3], default=2)
# Choices as a dict: the keys are shown, the function gets the value; the default
# is a key (or a value).
scale = Parameter[float](
    "scale", choices={"Small": 0.1, "Normal": 1.0}, default="Normal"
)


@node()
@bind(n=count, exponent=power, factor=scale)
def values(n: int, exponent: int, factor: float) -> list:
    """The first `n` **powers**, scaled.

    The result is a list with one value per index `i`, from `0` up to `n - 1`:

    ```python
    factor * i**exponent
    ```

    ## Inputs

    - `n` is the parameter *count*. It is limited to the range from 1 to 200, and its
      arrows step by 10.
    - `exponent` is the parameter *power*, one of the choices 1, 2 and 3.
    - `factor` is the parameter *scale*, chosen by name: *Small* is 0.1 and *Normal*
      is 1.

    ## What depends on it

    1. `threshold` returns a parameter whose range is that of these values.
    2. `pick` offers the first and last of them as choices.
    3. `sample` offers some of them as a list.
    """
    return [factor * i**exponent for i in range(n)]


@node()
@bind(data=values)
def threshold(data: list) -> Parameter[float]:
    "What can be entered depends on the data"
    top = max(data)
    return Parameter[float](min=0.0, max=top, step=top / 20, default=top / 2)


@node()
@bind(data=values)
def pick(data: list) -> Parameter[float]:
    "So can the choices, here a dict"
    return Parameter[float](
        choices={"first": data[0], "last": data[-1]}, default=data[-1]
    )


@node()
@bind(data=values)
def sample(data: list) -> Parameter[float]:
    "Or a list of choices, taken from the data"
    return Parameter[float](choices=data[:: max(1, len(data) // 5)], default=data[0])


@node()
@bind(data=values, least=threshold, name=title)
def above(data: list, least: float, name: str) -> str:
    "Gets the value entered for threshold"
    return f"{name}: {sum(v >= least for v in data)} of {len(data)}"


@node()
@bind(first=pick, second=sample)
def chosen(first: float, second: float) -> float:
    return first - second


@node()
@bind(data=values)
def window(data: list) -> Parameter[int] | None:
    "Not used for fewer than 10 values: then it returns None"
    if len(data) < 10:
        return None
    return Parameter[int](min=1, max=len(data) // 2, default=3)


@node()
@bind(data=values, size=window)
def smoothed(data: list, size: int | None) -> list:
    "Running means over `window` values; the values themselves while it is not used"
    if size is None:
        return data
    return [sum(data[i : i + size]) / size for i in range(len(data) - size + 1)]


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
