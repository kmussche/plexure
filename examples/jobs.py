"""Jobs declared in the code: nodes computed, and files written, for many values.

A job from the Jobs tab or `plexure job` is the user's; one declared here with
`plexure.job(...)` is the file's. It is listed with the others, marked 📄 (and
"from the code" in `plexure job`), and can be started, paused, resumed and
cancelled there, but not edited or deleted: change it in this file and reload.
"Duplicate" in the tab makes a job of your own like it.

* `energy` is automatic: it computes `energy` for every window and for frequencies
  1 to 5 as soon as the file is loaded (and again when what it computes is
  recomputed or cleared), two at a time, in the background.
* `pictures` waits until you start it ("Start" in the Jobs tab, or `plexure job run
  ID`). It writes `jobs-out/{window}/f{frequency}/picture.png` for every combination,
  below the root; a file which exists with other contents is not replaced until
  you confirm it.
* `tables` waits too. It writes the samples as `jobs-out/table_{frequency}.csv`, and
  once as Parquet. The file name extension chooses the format.

If something is wrong with a job (say a name which is not a parameter) the file
still loads: the job is listed with the problem and cannot be started.

Run `python examples/jobs.py` to open it in the native UI, or
`python examples/jobs.py --web` to serve it in the web UI.
"""

import enum
import sys

import numpy as np
import polars as pl

import plexure
from plexure import Parameter, bind, image, node


class Window(enum.Enum):
    HANN = "hann"
    HAMMING = "hamming"
    NONE = "none"


window = Parameter[Window]("window", default=Window.HANN)
frequency = Parameter[float]("frequency", default=1.0, min=0.5, max=10, step=0.5)


@node(cache=True)
@bind(window=window, frequency=frequency)
def signal(window: Window, frequency: float, points: int = 128) -> np.ndarray:
    "A sine with a window applied"
    x = np.linspace(0, 2 * np.pi, points)
    shape = {
        Window.HANN: np.hanning(points),
        Window.HAMMING: np.hamming(points),
        Window.NONE: np.ones(points),
    }[window]
    return np.sin(frequency * x) * shape


@node(persist=True, version="1")
@bind(samples=signal)
def energy(samples: np.ndarray) -> float:
    "Kept in the database: a job fills it for the values it names"
    return float(np.sum(samples**2))


@node()
@bind(samples=signal)
@image(dims="HxW", vmin=-1, vmax=1)
def picture(samples: np.ndarray) -> np.ndarray:
    "The signal with itself, as an image a job can write to a file"
    return np.outer(samples, samples)


@node()
@bind(samples=signal)
def table(samples: np.ndarray) -> pl.DataFrame:
    "The samples as a table, which a job can write as CSV, Parquet and others"
    return pl.DataFrame({"index": np.arange(len(samples)), "value": samples})


# Parameters are named by the `Parameter`, or by their label, as `plexure job` names
# them; the values are a list, `plexure.Range(start, stop, step)`, `plexure.ALL` (every
# choice) or `plexure.RECENT`. The last axis changes fastest.
plexure.job(
    "energy",
    targets=[energy],
    axes={window: plexure.ALL, frequency: plexure.Range(1, 5, 1)},
    automatic=True,
    parallel=2,
)

# Where the files go: `{node}`, `{index}` (of a batch of images) and the labels of
# the axes in braces. `plexure.Export(path, width=, height=)` also sets the size of
# a plot.
plexure.job(
    "pictures",
    targets=[picture],
    axes={window: [Window.HANN, Window.HAMMING], "frequency": [1, 2, 5]},
    exports={picture: "{window}/f{frequency}/{node}.png"},
    base="jobs-out",
)

# Tables are written as `.csv`, `.tsv`, `.parquet`, `.arrow`, `.json`, `.ndjson` or
# `.xlsx` (which needs the package `xlsxwriter`).
plexure.job(
    "tables",
    targets=[table],
    axes={frequency: [1, 2]},
    exports={table: "table_{frequency}.csv"},
    base="jobs-out",
)


if __name__ == "__main__":
    plexure.show(web="--web" in sys.argv)
