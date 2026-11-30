"""Querying the database: nodes which get all stored results of another node.

Run `python examples/queries.py` to open it in the native UI, or
`python examples/queries.py --web` to serve it in the web UI. Then:

1. Change `learning_rate`, `steps` and `dataset` a few times. Every new result of
   `experiment` is one more row, and the nodes querying it run again.
2. Go back to values you had: `experiment` comes from the database, so nothing is
   new and `runs`, `best` and `chart` stay as they are.
3. "⟳ Reload", or close plexure and start it again: the rows are still there.
4. 🗑 of `experiment` removes them, and the queries get an empty data frame.

💾 in the row of `experiment` shows what is stored, which is what a query gets.
In the graph, the dashed edges are queries.

`query(experiment)` is short for `query(experiment, "history")`: the history of a node
is the only thing to query of it.

The nodes show the ways of using it:

- `runs`, `best` and `chart` only query. They have no parameters, do not wait for
  `experiment` and work with whatever is stored, also with nothing.
- `rank` also binds `experiment` itself: it waits for the current result and
  compares it with all of them.
- `best_of_dataset` shares a parameter with `experiment`: `dataset` is its current
  value, the query still has the rows of every dataset. It does not wait, so
  after choosing another dataset it runs once with the old rows and again when the
  new result is stored.
- `typical` keeps its results with `persist`: they are found again by the data they
  were computed from, as is what is downstream of it (`verdict`).

It needs matplotlib and Polars.
"""

import sys
import time
from typing import Literal

# matplotlib imports numpy, which has to come before polars: the other way round
# crashes with nixpkgs.
import matplotlib.figure
import polars as pl

import plexure
from plexure import Parameter, bind, node, query

Dataset = Literal["small", "large"]

# The database needs explicit parameters to have a name.
dataset = Parameter[Dataset]("dataset")


# Only `persist` nodes returning float, int, bool or str can be queried. Change the
# version whenever it would return something else for the same parameters: the
# rows of other versions are not part of a query.
@node(persist=True, version="1")
@bind(dataset=dataset)
def experiment(
    dataset: Dataset = "small", learning_rate: float = 0.1, steps: int = 50
) -> float:
    "A pretend training run, returning its loss"
    time.sleep(1)
    noise = 0.5 if dataset == "small" else 0.2
    return noise + (learning_rate - 0.25) ** 2 + 1 / (1 + steps)


# The data frame has a column per parameter upstream of `experiment` (`dataset`,
# `learning_rate`, `steps`), one per versioned node upstream and `result`.
@node()
@bind(experiments=query(experiment))
def runs(experiments: pl.DataFrame) -> pl.DataFrame:
    "Everything tried so far, the best first"
    return experiments.sort("result")


@node()
@bind(experiments=query(experiment))
def best(experiments: pl.DataFrame) -> str:
    "The best run"
    # Nothing may be stored yet: the columns are there all the same.
    if experiments.is_empty():
        return "no experiments yet"
    row = experiments.sort("result").row(0, named=True)
    return (
        f"loss {row['result']:.3f} with learning_rate={row['learning_rate']}, "
        f"steps={row['steps']} on {row['dataset']} ({len(experiments)} runs)"
    )


@node()
@bind(experiments=query(experiment))
def chart(experiments: pl.DataFrame) -> matplotlib.figure.Figure:
    "Loss by learning rate"
    figure = matplotlib.figure.Figure()
    axes = figure.subplots()
    for (name,), group in experiments.group_by("dataset", maintain_order=True):
        axes.scatter(group["learning_rate"], group["result"], label=name)
    axes.set_xlabel("learning_rate")
    axes.set_ylabel("loss")
    if not experiments.is_empty():
        axes.legend()
    return figure


# Binding the node itself as well makes it wait for the current result, and its
# parameters are parameters of this node too.
@node()
@bind(loss=experiment, experiments=query(experiment))
def rank(loss: float, experiments: pl.DataFrame) -> str:
    "How the current run compares"
    # After 🗑 the result is still shown, but no longer stored.
    if experiments.is_empty():
        return "nothing stored to compare with"
    better = experiments.filter(pl.col("result") < loss).height
    return f"number {better + 1} of {len(experiments)} runs"


# `dataset` here is the value chosen now; the rows have the column `dataset`.
@node()
@bind(dataset=dataset, experiments=query(experiment))
def best_of_dataset(dataset: Dataset, experiments: pl.DataFrame) -> str:
    "The best loss on the chosen dataset"
    of_dataset = experiments.filter(pl.col("dataset") == dataset)
    if of_dataset.is_empty():
        return f"no runs on {dataset} yet"
    return f"{of_dataset['result'].min():.3f} in {len(of_dataset)} runs on {dataset}"


# Kept by `quantile` and by the data: after 🗑 of `experiment`, or with a new row,
# it computes again, and data it has seen before finds the result of back then.
@node(persist=True, version="1")
@bind(experiments=query(experiment))
def typical(experiments: pl.DataFrame, quantile: float = 0.5) -> float:
    "A slow summary, kept in the database"
    time.sleep(1)
    if experiments.is_empty():
        return 0.0
    # Not None: there are rows.
    return experiments["result"].quantile(quantile)  # pyright: ignore[reportReturnType]


@node(cache=True)
@bind(value=typical)
def verdict(value: float) -> str:
    "Downstream of a query"
    if value == 0:
        return "nothing to judge"
    return "good" if value < 0.4 else "keep trying"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
