"""Data frames of pandas, PyArrow and Polars in one graph.

Every table opens in a tab of its own. An input annotated with another library
than the one which made the frame is given it converted.
"""

import pandas as pd
import polars as pl
import pyarrow as pa

import plexure
from plexure import bind, node

rows = plexure.Parameter[int]("rows", min=1, max=100_000, default=1000)


@node()
@bind(n=rows)
def readings(n: int) -> pd.DataFrame:
    # The index says something, so it is shown as a column.
    return pd.DataFrame(
        {"value": [(i * 7919) % 101 for i in range(n)]},
        index=pd.RangeIndex(100, 100 + n, name="sensor"),
    )


@node()
@bind(data=readings)
def per_value(data: pl.DataFrame) -> pl.DataFrame:
    return data.group_by("value").len().sort("value")


@node()
@bind(counts=per_value)
def common(counts: pa.Table) -> pa.Table:
    return counts.sort_by([("len", "descending")]).slice(0, 10)
