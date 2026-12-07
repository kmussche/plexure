"""An example compute graph.

Run `python examples/basic.py` to open it in the native UI, or
`python examples/basic.py --web` to serve it in the web UI.
"""

import sys

import polars as pl

import plexure
from plexure import Parameter, bind, node, transform


@node()
def compute() -> int:
    "Some very complex computation"
    return 42


@node()
@bind(value=compute)
def answer(value: int) -> str:
    "Formulate the answer to the ultimate question"
    return f"The answer is {value}"


@node()
def foo(x: float) -> float:
    "Non-bound inputs result in implicit parameter definitions"
    return 2 * x


param = Parameter[float]("x")


@node()
@bind(x=param)
def bar(x: float) -> float:
    "Binding inputs to a Parameter results in explicit parameter definition"
    return 2 * x


@node()
@bind(y=param, z=bar)
def baz(y: float, z: float) -> float:
    "The same explicit parameter can be bound in multiple nodes"
    return 3 * y + z


@node()
def table(rows: int = 1_000_000) -> pl.DataFrame:
    "A Polars data frame, shown as a sortable table"
    return pl.DataFrame({"n": pl.int_range(rows, eager=True)}).with_columns(
        square=pl.col("n") ** 2,
        remainder=pl.col("n") % 7,
        label=pl.format("item {}", pl.col("n")),
    )


@node()
@bind(count=transform(table, lambda df: df.height))
def summary(count: int) -> str:
    "A transform takes the number of rows of the table, without a node of its own"
    return f"{count:,} rows"


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
