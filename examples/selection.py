"""Selecting: set parameters by clicking a row of a data frame.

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


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
