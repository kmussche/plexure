"""Selecting: set parameters by clicking a row of a data frame or of stored results,
or from the callbacks of a plot.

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

Plots set parameters with `setter`:

7. Open the plot of `chart` (📈) and click a point: `city` and `country` are set
   to it, and the point is circled. This works while neither pan (✋) nor zoom
   (🔍) is chosen.

In the graph, the dotted edges lead from a node to what it sets.

It needs matplotlib and Polars.
"""

import sys
from collections.abc import Callable

import matplotlib.pyplot as plt

# matplotlib imports numpy, which has to come before polars: the other way round
# crashes with nixpkgs.
import polars as pl
from matplotlib.figure import Figure

import plexure
from plexure import Parameter, bind, node, select, setter

city = Parameter[str]("city")
country = Parameter[str]("country")
# The database needs explicit parameters to have a name.
rate = Parameter[float]("learning_rate", default=0.1)
target = Parameter[float]("target")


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


# `setter(parameter)` gives the input a function which sets it, to be called from
# the callbacks of a plot. What one event sets is applied together.
@node()
@bind(frame=cities, choose_city=setter(city), choose_country=setter(country))
def chart(
    frame: pl.DataFrame,
    choose_city: Callable[[str | None], None],
    choose_country: Callable[[str | None], None],
) -> Figure:
    "Click a point"
    figure, axes = plt.subplots()
    names = frame["city"].to_list()
    axes.scatter(range(len(names)), frame["thousands"], picker=True, pickradius=8)
    axes.set_xticks(range(len(names)), names)
    axes.set_ylabel("thousand inhabitants")
    # Highlighting is up to the node: it lasts until it is computed again.
    (mark,) = axes.plot([], [], "o", markersize=14, fillstyle="none")

    def picked(event):
        index = int(event.ind[0])
        choose_city(names[index])
        choose_country(frame["country"][index])
        mark.set_data([index], [frame["thousands"][index]])
        figure.canvas.draw_idle()

    figure.canvas.mpl_connect("pick_event", picked)
    return figure


# Clicking a stored result restores `learning_rate` and `steps` by itself;
# `@select` adds what else the click sets, by column of the table.
@node(persist=True, version="1")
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
