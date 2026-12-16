"""Many nodes working on one data frame at once, to try how they get along.

Change `rows` or `rounds` again and again, or raise "Runs at once" in the session
settings. Should a node ever not finish, "Diagnose" in the Runs tab (or
`plexure diagnose`) says where its thread is.
"""

import logging

import polars as pl

from plexure import Run, bind, node

log = logging.getLogger(__name__)


@node()
def table(rows: int = 20_000) -> pl.DataFrame:
    return pl.DataFrame({"value": range(rows), "group": [i % 50 for i in range(rows)]})


@node()
@bind(df=table)
def sums(df: pl.DataFrame, run: Run, rounds: int = 5) -> pl.DataFrame:
    result = df.group_by("group").agg(pl.col("value").sum())
    for i in run.track(range(rounds)):
        log.debug("round %d", i)
        result = df.group_by("group").agg(pl.col("value").sum())
    return result.sort("group")


@node()
@bind(df=table)
def shifted(df: pl.DataFrame) -> pl.DataFrame:
    # A function of Python, which the threads of polars have to take turns for.
    return df.head(1000).with_columns(
        shifted=pl.col("value").map_elements(lambda v: v + 1, return_dtype=pl.Int64)
    )


@node()
@bind(df=table)
def per_group(df: pl.DataFrame) -> pl.DataFrame:
    # Polars used from within polars.
    return df.group_by("group", maintain_order=True).map_groups(
        lambda group: group.sort("value", descending=True).head(1)
    )


@node()
@bind(df=table)
def largest(df: pl.DataFrame) -> pl.DataFrame:
    return df.sort("value", descending=True).head(10)


@node()
@bind(df=table)
def evens(df: pl.DataFrame) -> int:
    return df.filter(pl.col("value") % 2 == 0).height
