"""Dates, times and durations in tables, shown exactly, nanoseconds included.

Run `python examples/times.py` to open it in the native UI, or
`python examples/times.py --web` to serve it in the web UI. Open the table of a node
and choose a format in its "Times" menu: Unix timestamps, ISO 8601, the column's own
time zone, the local one, UTC or another, durations as `1d 02:03:04.5`, in words or in
total seconds with a number of decimals.
"""

import datetime as dt
import sys

import numpy as np
import polars as pl

import plexure
from plexure import node


@node()
def events(count: int = 5) -> pl.DataFrame:
    "A column of each kind: date, time, datetime with a time zone and duration"
    start = dt.datetime(2024, 3, 30, 22, 15, 30, 123456, tzinfo=dt.UTC)
    moments = [start + dt.timedelta(hours=7 * i, microseconds=i) for i in range(count)]
    return pl.DataFrame(
        {
            "date": [m.date() for m in moments],
            "time": [m.time() for m in moments],
            "amsterdam": pl.Series(
                moments, dtype=pl.Datetime("ns", "UTC")
            ).dt.convert_time_zone("Europe/Amsterdam"),
            "elapsed": pl.Series([m - start for m in moments], dtype=pl.Duration("us")),
        }
    )


@node()
def stamps(count: int = 4) -> np.ndarray:
    "A numpy array of datetime64 is a table too; NaT is shown as null"
    start = np.datetime64("2024-03-01T12:34:56.123456789", "ns")
    values = start + np.arange(count) * np.timedelta64(1, "D")
    values[-1] = np.datetime64("NaT")
    return values


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
