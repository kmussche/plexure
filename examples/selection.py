"""Selecting: set parameters by clicking a row of a data frame or of stored results.

Run `python examples/selection.py` to open it in the native UI, or
`python examples/selection.py --web` to serve it in the web UI. Then:

1. Open the table of `cities` (📋) and click a row: `city` and `country` are set
   from it, and `detail` is computed. The row stays highlighted, also when you
   sort the table.
2. ✖ above the table unselects: both parameters are unset.
3. Type another `city` by hand: the highlight goes, as the row no longer says
   what the parameters have.
4. Click a row of `largest` instead: it sets `city` too, so the highlight of
   `cities` goes.

Stored results can be selected in too:

5. Change `learning_rate` and `steps` a few times, then open 💾 "Show stored
   results" in the "…" menu of `experiment`.
6. Click a row: the parameters it was computed with are restored, and `loss`
   comes from the database. `@select(result=target)` also sets `target` to the
   row's result, which `gap` compares with.

In the graph, the dotted edges lead from a node to what selecting in its table
sets.

It needs Polars.
"""

import sys

import polars as pl

import plexure
from plexure import Parameter, bind, node, select

city = Parameter(str, name="city")
country = Parameter(str, name="country")
# The database needs explicit parameters to have a name.
rate = Parameter(float, name="learning_rate", default=0.1)
target = Parameter(float, name="target")


# `@select(column=parameter)`: clicking a row sets each parameter to the row's
# value in that column, all at once.
@node()
@select(city=city, country=country)
def cities() -> pl.DataFrame:
    "Click a row"
    return pl.DataFrame(
        {
            "city": ["Amsterdam", "Utrecht", "Antwerp", "Ghent", "Lyon", "Nantes"],
            "country": ["NL", "NL", "BE", "BE", "FR", "FR"],
            "thousands": [920, 370, 530, 265, 520, 320],
        }
    )


# Another table setting the same parameter: the last selection wins.
@node()
@bind(frame=cities)
@select(city=city)
def largest(frame: pl.DataFrame) -> pl.DataFrame:
    "The three largest"
    return frame.sort("thousands", descending=True).head(3)


# What needs the selected value binds the parameter, as usual.
@node()
@bind(frame=cities, name=city, code=country)
def detail(frame: pl.DataFrame, name: str, code: str) -> str:
    "About the selected city"
    size = frame.filter(pl.col("city") == name)["thousands"]
    if size.is_empty():
        return f"there is no city called {name}"
    return f"{name} ({code}) has {size[0]} thousand inhabitants"


# Clicking a stored result restores `learning_rate` and `steps` by itself;
# `@select` adds what else the click sets, by column of the table.
@node(db=True, version="1")
@bind(learning_rate=rate)
@select(result=target)
def experiment(learning_rate: float, steps: int = 50) -> float:
    "A pretend training run, returning its loss"
    return (learning_rate - 0.25) ** 2 + 1 / (1 + steps)


@node()
@bind(loss=experiment, best=target)
def gap(loss: float, best: float) -> str:
    "The current run against the one selected"
    return f"{loss - best:+.4f} from the target {best:.4f}"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
