# Plexure reference

## Idea

Plexure turns a Python file into a compute graph: functions are nodes, and inputs that
are not bound to a node become parameters you fill in. Nodes run as soon as their inputs
are there.

- A **node** is a function with `@plexure.node()`. Its type annotations say what it
  takes and gives.
- `@plexure.bind` connects an input to another node, or to a `Parameter` which several
  nodes share. What is not bound is a parameter of its own.
- Plexure computes what the values are there for, computes again what depends on a value
  you change, and shows the results: text, tables, images, plots.

The sections go from there: running a file, nodes and parameters, data types and their
views, keeping results, and then the advanced features. The command line is last.

## Running

- `plexure ui FILE.py` opens the native UI, `plexure web FILE.py` serves the web UI
  (`--port 8080`, `--host 0.0.0.0`). Without a file, choose one in the file browser;
  `--root DIRECTORY` says what it shows, and its 📂 button chooses another folder.
  "Modules" there lists only the files which define nodes (with `@plexure.node()` or an
  imported `node` in the file itself). "Filter by name" finds files in either by fuzzy
  matching as in fzf; Enter opens the best match.
- Choosing another file keeps the Python session of the one before, with its results.
  The power button next to a file in the file browser ends its session (hover for the
  memory it uses).
- `plexure docs` prints this text.
- `plexure agent setup claude` (or `pi`) installs it as a skill for that AI coding agent
  in the current project (`--dir DIRECTORY` for another one), as
  `.claude/skills/plexure/SKILL.md` or `.pi/skills/plexure/SKILL.md`. `--force` replaces
  a file Plexure did not write.
- `plexure agent update` writes the skills the project already has again, for all agents:
  run it after upgrading.
- Plexure imports your file with `$PLEXURE_PYTHON` (default `python3`), which must be
  able to `import plexure`: activate your virtual environment first.
- From a script, `plexure.show()` or `plexure.show(web=True, port=8080)` does the same.
  Put it under `if __name__ == "__main__":`.
- "Reload" imports the file again. The session settings (⚙) next to it choose what
  happens when the file changes: nothing, the "Reload" button is highlighted so that you
  reload when it suits you, or it is reloaded automatically. "The file" includes the
  modules of your project which it imported (those below its directory, not in hidden
  directories or `site-packages`); modules imported later, inside a node function, are
  not watched. A file that fails to import leaves the previous graph working.
- Reloading does not wait for your libraries to be imported again: Plexure keeps a spare
  Python process which has them already, at the cost of their memory a second time. If
  your script sets something up *before* importing a library, such as an environment
  variable which it reads at import, start with `--no-spare`.
- The web UI runs your code on request. With `--host`, anyone who can reach it can run
  any Python file below the root. Changing the root there is only possible on the same
  machine and when listening there, unless `--allow-root-change` is given, with which
  anyone who can reach the server can run any Python file of its machine.

Optional dependencies: `plexure[polars]`, `plexure[pandas]` and `plexure[pyarrow]` (both
with Narwhals), `plexure[image]` (numpy, Pillow, tifffile), `plexure[pydantic]`,
`plexure[plot]` (matplotlib), `plexure[plotnine]`, `plexure[imgui]` (Dear ImGui Bundle,
for views).

### User interface

- Control has four sections: Scopes (see below), Parameters (hover a name for its type, limits
  and documentation), Nodes, a row per node, and Tabs, the pinned result tabs in the colour of their
  scope (click to bring one to the front, drag it onto a scope to move it). "↺ Reset" gives all parameters their current
  defaults again (below another scope it takes every value from above). "Parameter nodes" hides the rows of nodes returning a `Parameter`.
  The ⚙ at the right of "Nodes" chooses what each row has besides the value: the button
  showing the result, "Recompute", "Show/Clear stored results" and "Debug display" as
  buttons (those not chosen are in the row's "…" menu), and icons for whether the node is
  cached (⚡) or kept in the database (🗄), as it is in effect: not while debug display is on.
  The choice is kept.
- Runs lists what waits for confirmation, what is running and what has run, each with the
  parameter values, the time it started and how long it took. Results found in the cache
  or database are no runs. Hover a node to see which worker a run was sent to and for what
  (the parameters, a scope or a tab). A run marked "lost" was not known to the worker, though it had
  been sent to it: Plexure noticed and computed it again. It is not kept across restarts. The Statistics tab (📊, in the
  View menu) adds up the runs per node: how many were done, failed or cancelled, and the last,
  mean, median, minimum, maximum and total time of those which finished. It is a table like
  those of data frames: click a header to sort, hide columns in the "Columns" menu, drag the
  edge of a header to change a width, choose how durations are written in "Times"; click a
  row to select its node; "Reset" starts counting again.
- The toolbar's 🌙 switches between dark and light.
- Click a node or parameter to select it; ⬅ and ➡ below the graph and below the output
  table show what it depends on and what depends on it, with 🔗 also through the nodes
  which define parameters. Drag boxes to rearrange the graph: where they are is kept, a reload only places what is new, and ⊞ below the graph lays it all out again (↺ shows all of it). Shift or Ctrl and a click adds a box to the selection or takes it out, Shift and a drag on empty space draws a band which selects the boxes it touches, Ctrl+A selects all and Escape or a click on empty space none; selected boxes are dragged together, and with two or more selected ⊞ (and "Reset layout of selected" in the right-click menu of a box) lays out only those. 🔓 locks the layout: dragging a box then pans the view instead of moving it. Hover an edge to see what
  kind of relation it is and between what; click it to keep that shown. The header of a node
  has marks for `cache=True` (⚡), `persist=True` (🗄) and `confirm=True` (✔), strong when the
  result the node has now came from the cache or the database, and an eye (👁) when it has a result:
  click it for a small preview of the result next to the node (a thumbnail of an image or plot, the
  shape of a table, the text of a value), and again to close it.
- The top right shows the memory used (hover for the parts) and the framerate.
- When the web UI cannot reach its server, as while that restarts, the toolbar says
  "OFFLINE" and what needs the server is disabled; what the page already shows can still be
  looked at. It reconnects by itself.
- Tables, images, plots and values have a ⛶ button (while the pointer is over them) and the
  F key to fill the whole window; 🗕, F or Escape go back.

### Scopes

Scopes are named sets of parameter values in a tree, like directories: each sets some
parameters and takes the others from the scope above it, then the default of the
parameter. `Default` is made when a file is loaded and holds the values of the parameters
until you make others. The scopes belong to the file's session, so the command line
(`plexure scope`, `--scope PATH`) and every UI see the same ones, and they are kept with
the file.

- The Scopes section of Control (closed at first; its header names the scope shown) is the
  tree of scopes. Click a scope to show it, drag it onto another scope to move it. The context
  menu of a scope makes a new scope below it, renames it, moves it ("Move to…") or deletes
  it (what was below it moves up; refused while a job uses it); "+ New scope" makes one at
  the top. Which scope a UI shows is its own.
- A top-level scope starts with the defaults as values of its own, copied when it first
  has the parameter: a later change of a default in the code does not change them ("↺"
  beside a field copies the current one). Only a parameter without a default is empty, until
  you enter a value, and a value is not taken away again. Below another scope each parameter
  says whether the scope uses the parent's value or sets one: dropdowns (choices, `bool`)
  begin with "Use parent: X"; beside other fields a button opens a menu of the two, and an
  inherited value is grayed, with where it comes from. The outputs show
  the nodes with the scope's values; Recompute, Confirm and Run act there. Debug display is
  turned on in a scope and holds below it.
- Only what a scope shown or with open tabs needs is computed; results which do not depend
  on what it sets are shared with the others.

### Values per tab

A table, image, plot or value tab **follows** the scope shown: select another scope and it
shows its node there. What you do in it (selecting a row, a plot's setter, Recompute) is
done in that scope. Pin a tab to keep it in one scope, to see a node with other values next
to the others (the same plot for two `method`s, say):

- "📌 Pin" in the bar at the top of the tab keeps it in the scope shown now; press it again
  to follow the scope shown again. The buttons of Nodes open following tabs; pinned ones are
  listed in the Tabs section of Control.
- "📌 Pin values" makes a scope below the tab's, named `pinned 1` and so on, which sets the
  values the result has now, and pins the tab to it: the tab stays as it is when the scope
  above changes. Change its values like those of any scope; ✏ in the bar selects it.
- "Duplicate tab" (🗐 in that bar, or right-click the tab) opens another tab of the same
  node, pinned to such a scope of its own: one node, several tabs.
- A scope made so goes when its last tab is closed, unpinned or moved elsewhere, unless you
  renamed it, made scopes below it or a job uses it; while you have it selected it stays.
  Quitting keeps it.
- Right-click a tab to give it a title ("Title", then Enter; "Reset title" brings back the
  node's name) or to pin it to another scope ("Pin to scope…", "Move to scope…"). With
  several scopes a pinned tab's title says which one (`curves · tuning`) and it is tinted
  with the scope's colour, shown as a dot in the path above the parameters. Sort, zoom and
  plot settings are the tab's, the same in every scope.
- In a pinned tab, what you do (Recompute, Confirm and Run in the bar, selecting a row, a
  plot's setter) is done in its scope, so it reaches the other tabs there. Editing metadata
  works in every tab (it edits the records of the key values the tab has); a tab shows what
  the node displayed with its values if debug display is on in the scope it shows.
- Drag tabs to dock them elsewhere. "View" shows and hides the panels and the file
  browser, and resets the layout. The file browser stays left or right.
- Values, node positions, the layout, open tabs and plot settings are remembered per
  file, the theme
  for all: for the native UI in `$XDG_STATE_HOME/plexure/` (`~/.local/state/plexure/`),
  for the web UI in the browser, per address. Results are computed again, but for those in
  the database (and its files).

### Journal

Write down what you see: "📝" in the bar of a result tab, or "Add note…" in the menu of a
node, makes a note in Markdown with the values the result was computed with (no picture).
View, "Journal" lists the notes of the file, the newest first; edit or delete them there.
Click the node of a note to open it with its values again: Plexure makes a scope which sets
them and pins a tab to it (the scope goes when the tab does). Where the node or a parameter
is gone, the note says what it cannot restore. Notes are kept in the database of results of
the script, beside the results (also without `persist` nodes).

## Nodes and parameters

### @node()

Makes a function a node. Write the parentheses. Every parameter and the return value need
a type annotation, and `*args` and `**kwargs` are not allowed. The docstring documents
the node, see "Documentation of nodes, parameters and files". The result can still be called like the function. The
options are `browser=True` (see "Nodes in the browser"), `worker="name"` (see "Named
workers") and `cache`, `cache_size`, `persist`
and `version` (see "Keeping results").

```python
from plexure import node

@node()
def greeting(name: str = "world", times: int = 2) -> str:
    "Inputs that are not bound are parameters; defaults prefill them"
    return " ".join([f"hello {name}"] * times)
```

### @bind(input=source, ...)

Connects inputs to other nodes or to explicit parameters. It goes below `@node()`.
Several can be stacked, each input bound once. Only things defined earlier can be bound,
so there are no cycles. Types are not checked between nodes. Names of nodes are unique in a
file (see "Libraries of nodes" for using a node twice).

```python
from plexure import Parameter, bind, node

scale = Parameter[float]("scale")

@node()
def values(count: int = 5) -> list:
    return list(range(count))

@node()
@bind(items=values, factor=scale)
def scaled(items: list, factor: float) -> list:
    return [factor * item for item in items]

@node()
@bind(items=scaled, factor=scale)
def total(items: list, factor: float, offset: float = 0.0) -> float:
    return sum(items) / factor + offset
```

`Parameter[type](name=None)` has one value, shared by all inputs bound to it. The type
goes in the brackets. Above,
`scale` has no value until you enter one, and `offset` is a parameter of `total` alone.

### Parameter[type](name=None, ...): limits and choices

```python
from plexure import Parameter, bind, node

count = Parameter[int]("count", min=1, max=100, step=5, default=10)
label = Parameter[str]("label", min_length=1, max_length=20, default="run")
# Choices as a list show the values; as a dict they show the keys.
method = Parameter[str]("method", choices=["linear", "cubic"], default="linear")
speed = Parameter[float]("speed", choices={"Fast": 0.1, "Exact": 0.001}, default="Fast")

@node()
@bind(n=count, title=label, kind=method, tolerance=speed)
def describe(n: int, title: str, kind: str, tolerance: float) -> str:
    return f"{title}: {n} {kind} at {tolerance}"
```

- `min` and `max` (inclusive, `float` and `int`), `min_length` and `max_length` (`str`).
  A value outside them is marked invalid and counts as no value; it is not clamped. If the
  limits or choices change so that a value is no longer allowed, the default takes its
  place.
- `step` adds up and down arrows (also the arrow keys). Any value can still be typed.
- `choices` (`float`, `int`, `bool`, `str`), a list or a dict from labels to values, makes
  a dropdown; the function gets the value. With a dict, `default` may be a key (as shown)
  or a value; a key wins if it is also the value of another choice. Not together with the
  above.
- `default` is the value until one is entered; it goes before Python defaults.
- `description` says what the parameter is for, see "Documentation of nodes, parameters
  and files". It goes with any type.

### Parameter types

Parameters can be:

- `float`, `int`, `bool` and `str`;
- `pathlib.Path`, with a file picker (see "Paths, recent values and searching");
- `enum.Enum` and its subclasses, chosen from a dropdown;
- `enum.Flag`, where any number of members can be ticked;
- `typing.Literal[...]`.

Other types cannot be entered: such an input is only usable if it has a default. `Optional`
and other unions are not supported.

```python
import enum
from typing import Literal
from plexure import node

class Colour(enum.Enum):
    RED = 1
    GREEN = 2

class Access(enum.Flag):
    READ = enum.auto()
    WRITE = enum.auto()

@node()
def describe(
    colour: Colour = Colour.RED,
    access: Access = Access.READ,
    case: Literal["lower", "upper"] = "lower",
) -> str:
    text = f"{colour.name} {access.name}"
    return text.lower() if case == "lower" else text
```

### Paths, recent values and searching

An input annotated `pathlib.Path` is a parameter with a file picker ("📂"), and the
function gets a `Path`.

```python
from pathlib import Path

from plexure import Parameter, bind, node

data = Parameter[Path]("data", extensions=[".csv", ".parquet"], keep_recent=True)
output = Parameter[Path]("output", path_type="directory", default=Path("results"))
query = Parameter[str]("query", keep_recent=50, enable_search=True)
split = Parameter[str]("split", choices=["train", "val", "test"], enable_search=True)

@node()
@bind(source=data, target=output, text=query, part=split)
def describe(source: Path, target: Path, text: str, part: str) -> str:
    return f"{text} in {part} of {source.name}, into {target}"
```

- The "📂" button opens one picker for files and folders, the same everywhere: a breadcrumb,
  a path to type (Tab completes a name, Enter opens it), folders first with a filter,
  arrow keys, double-click, Escape and the folders you picked from before. Paths are those
  of the machine Plexure runs on, also in the web UI.
- `extensions` (such as `".csv"`) filters the files; `path_type` is `"file"`,
  `"directory"` or `"both"` (the default without `extensions`, else `"file"`). Existence is
  not checked: type the name of a file to be written into the field.
- Relative paths are relative to the directory Plexure runs in.
- Nodes can return a `Path`. It is shown as text and treated like a `str` result, also by
  `persist` and `query` (a history has it as text).
- `keep_recent` (`str` and `Path`, not with `choices`) keeps the values used, `True` for
  20, in the database of results; "🕘" lists them to pick or forget.
- `enable_search` adds a fuzzy search to the dropdown of `choices` or to the recent values,
  where those are strings (not for lists of numbers).

### Documentation of nodes, parameters and files

Docstrings of nodes and files and the `description` of parameters are Markdown:

```python
"""Estimates the **mean** of samples."""

from plexure import Parameter, bind, node

size = Parameter[int]("size", default=100, description="How many *samples* to draw")

@node()
@bind(n=size)
def mean(n: int) -> float:
    """The mean of `n` samples.

    - They are the numbers from 0 up to `n`.
    """
    return sum(range(n)) / n
```

In Control the pointer over the name of a parameter or node shows it, and in the
file browser over a file the docstring of the module (read without importing the file).
Of a long one the tooltip has the beginning, and "Read more…" opens a window with all of
it. The graph shows the first line of a node's docstring. A returned `Parameter` can have
a `description` too, shown once its node has run.

### Parameters defined by nodes

When the limits or choices depend on data, return the `Parameter` from a node, annotated
`Parameter[type]`, and bind inputs to that node. They get the value entered.

```python
from plexure import Parameter, bind, node

@node()
def measurements(count: int = 20) -> list:
    return [n * 0.5 for n in range(count)]

@node()
@bind(values=measurements)
def threshold(values: list) -> Parameter[float]:
    return Parameter[float](min=0.0, max=max(values), step=0.5, default=max(values) / 2)

@node()
@bind(values=measurements, least=threshold)
def above(values: list, least: float) -> int:
    return sum(value >= least for value in values)
```

- The parameter has the node's name; do not give it a `name`.
- `type` is `float`, `int`, `bool`, `str`, an enum, a flag or a `Literal`.
- `above` also binds `measurements` itself: a parameter is not the data it was made from.
  Only the value entered is passed on, and only it counts for `cache` and `persist`.
- Until you enter a value it follows `default`. A value no longer allowed is marked invalid.
- `above` waits while `threshold` is computed, and only runs again if the value changes.
- Not with `persist` or `browser=True`.

A node annotated `Parameter[type] | None` (or `Optional[Parameter[type]]`) may return
`None`: its parameter is not used with the current settings.

```python
from plexure import Parameter, bind, node

@node()
def image(channels: int = 1) -> list:
    return [[n * c for n in range(4)] for c in range(1, channels + 1)]

@node()
@bind(planes=image)
def channel(planes: list) -> Parameter[int] | None:
    if len(planes) == 1:
        return None
    return Parameter[int](min=0, max=len(planes) - 1, default=0)

@node()
@bind(planes=image, picked=channel)
def shown(planes: list, picked: int | None) -> list:
    return planes[picked or 0]
```

- While it returns `None`, the input gets `None`, or its default if it has one: annotate
  it `type | None` or give it a default, else binding fails. It is as an input of a
  `conditional` which chooses no source: the value is not part of the keys of `cache` and
  `persist` (the column is empty), and changing it computes nothing.
- The parameter stays in Parameters, grayed out and not editable, with "not used"
  in its tooltip; `plexure show` says so. The value entered is kept, also by `plexure set`,
  and used as soon as the node returns a `Parameter` again.
- It cannot be the condition of a `conditional`.

### Computation

- A node runs when all its inputs have values; without parameters, right after loading.
- Independent nodes run in parallel threads, but at most 2 at a time: the others wait,
  what the tabs in front of you need first, then what else is in view, then the rest
  (jobs last). A heavy graph, or a machine with more cores, wants another number:
  "Runs at once" in the session settings (⚙), or `--max-runs N` on `plexure ui`, `web`,
  `serve` and `start`. A run underway is never stopped to make room, and a stale one keeps
  its place until it ends.
- Enter or leaving a field commits a value. A value is not taken away again: a field left
  empty changes nothing (but for a `str`).
- Changing a value reruns what depends on it. A run already underway is listed as stale
  and its result is dropped; it is only stopped if the node can be cancelled (see "Long
  computations").
- Open tables, images, plots and values keep the previous result, with a spinner, until
  the new one is there.
- An exception is shown in place of the output (traceback on hover); downstream nodes do
  not run.
- A result not matching the return annotation gets a warning: the "…" of its row is shown
  in the warning color, and its menu says why.
- `print` goes to the terminal Plexure was started from.
- `logging` records are shown in the Logging tab, filtered in its ⚙ popup by level and logger
  (and by the node selected in the graph, with "upstream" also the nodes it depends on and
  "this scope" for the runs the selected scope shows): all from `DEBUG` up of your own
  code (the script and the modules in its directory), and of libraries what Python logs anyway. No set-up is needed, and your handlers are
  left alone.

```python
import logging
from plexure import node

log = logging.getLogger(__name__)

@node()
def answer(question: float) -> float:
    log.debug("thinking about %s", question)
    return 42.0
```

## Data types and views

### Outputs

Outputs can be any type, and any value is passed to downstream nodes. Besides what a parameter
can be (see "Parameter types"), these are shown:

- `polars.DataFrame`, `pandas.DataFrame`, `pyarrow.Table`: "Show table" (📋), sortable, with hideable columns and a menu for the
  number format of float columns (decimals or scientific); columns are resized by dragging
  the edge of their header (double click: fit to the contents; "Columns" has "Fit columns"
  hides the row numbers and the column types);
  An input annotated with another of these libraries than it is given gets the frame
  converted (`df: pl.DataFrame` bound to a node returning pandas); without such an
  annotation it gets it as it is. A pandas index which says something becomes columns
  where the frame is shown, exported or converted. Lazy frames are not shown: collect
  them. Modin and cuDF are handled too, but not tested;
- numpy, torch and jax arrays of one or two axes: "Show table" too, a column of values or
  a grid (see "Arrays as tables");
- `PIL.Image.Image`, `plexure.Image`, and arrays with `@image`: "Show image" (🖼), with
  zoom and pixel values;
- `matplotlib.figure.Figure`, `plotnine.ggplot` and plotnine compositions: "Show plot" (📈);
- `plexure.ext.imgui.ImGui`: "Show plot" too, a view drawn with Dear ImGui (see "ImGui views");
- `dict`, `list`, `tuple`, named tuples, pydantic models and dataclasses: "Show value" (🔍),
  a tree in which data frames, arrays, images and figures can be opened too.

The annotation decides this. Other values are shown as text in the output table, with
"Show text" (🗗) where it does not fit. Large data stays in the Python process, so size is no
problem.

```python
from typing import NamedTuple

import matplotlib.pyplot as plt
import polars as pl
from matplotlib.figure import Figure
from plexure import bind, node

class Summary(NamedTuple):
    mean: float
    maximum: int

@node()
def table(rows: int = 1000) -> pl.DataFrame:
    return pl.DataFrame({"n": range(rows)}).with_columns(square=pl.col("n") ** 2)

@node()
@bind(frame=table)
def summary(frame: pl.DataFrame) -> Summary:
    return Summary(frame["n"].mean(), frame["square"].max())  # pyright: ignore[reportArgumentType]

@node()
@bind(frame=table)
def plot(frame: pl.DataFrame) -> Figure:
    fig, axes = plt.subplots()
    axes.plot(frame["n"], frame["square"])
    return fig
```

### Copying a table

"Copy" in the bar of a table tab (or "Copy table" in the tab's context menu) puts the whole
table on the clipboard, to paste into Excel, Word or PowerPoint. It is copied as the tab
shows it: its order, the columns not hidden and its number formats (with a decimal point).
Above 100 rows you are asked first. Cells are not selected one by one, and long texts are
cut as in the tab: for everything, export the table to a file (see "Exporting images, plots
and tables"). In the web UI the browser allows this only over HTTPS or on `localhost`
(a forwarded port counts).

### Dates and times in tables

Columns of dates, times, datetimes (with or without a time zone) and durations, and numpy
`datetime64`/`timedelta64` arrays, are shown exactly, nanoseconds included. The "Times"
menu of a table tab chooses a format for each kind: ISO 8601, Unix timestamps, the time
zone's own time or UTC, durations as `1d 02:03:04.5`, in words or as a total. See
`examples/times.py`.

### Arrays as tables

An array without `@image` is shown as a table of its numbers, like a data frame but never
sorted: the order of an array is what it says.

- One axis is a column `value`, two axes a column per column of the array, named by its
  number. The row numbers are those of the table. More than 1000 columns are cut off.
- numpy arrays and torch and jax arrays work (numpy has to be installed; torch tensors
  are detached and moved to the CPU for it). Not shown are arrays of objects, of
  structured data types, masked arrays and arrays of other numbers of axes: they are text.
- To see an array of three or more axes, choose the part to show with a node of your own,
  by a parameter.
- Arrays inside a dict, list, tuple or model have a "Show table" button of their own.

```python
import numpy as np
from plexure import bind, node

@node()
def volume(count: int = 4) -> np.ndarray:
    return np.random.default_rng(0).normal(size=(count, 5, 6))

@node()
@bind(batch=volume)
def slice_of(batch: np.ndarray, index: int = 0) -> np.ndarray:
    return batch[index % len(batch)]

@node()
def signal(samples: int = 100) -> np.ndarray:
    return np.sin(np.linspace(0, 6.28, samples))
```

### @image(dims=None, vmin=None, vmax=None, overlay=None, annotate=None)

Shows the arrays a node returns as images. It goes below `@node()`.

- `dims` names the axes, separated by `x`: `H` and `W`, optionally `B` (batch) and the
  number of channels `1`, `3` or `4`. Examples: `HxW`, `HxWx3`, `Bx1xHxW`, `Bx3xHxW`.
- `vmin` is black, `vmax` full intensity. By default the limits of integer types, and 0
  and 1 for booleans and floats.
- Anything `numpy.asarray` takes works. Move torch tensors to the CPU and detach them.
- It also applies to every array inside a returned dict, list, tuple or model.

```python
import numpy as np
from plexure import image, node

@node()
@image(dims="HxWx3")
def gradient(width: int = 128, height: int = 64) -> np.ndarray:
    y, x = np.mgrid[0:height, 0:width]
    channels = [x * 255 // width, y * 255 // height, 0 * x]
    return np.stack(channels, axis=-1).astype(np.uint8)

@node()
@image(dims="BxHxW", vmin=-1, vmax=1)
def waves(count: int = 4) -> np.ndarray:
    x = np.linspace(0, 2 * np.pi, 64)
    return np.stack([np.outer(np.sin(i * x), np.cos(x)) for i in range(1, count + 1)])
```

### Overlays: shapes drawn on images

`plexure.Rectangle(x, y, w, h, label=None, color=None)` is a rectangle in image pixels:
`(0, 0)` is the top left corner of the first pixel, `x` goes right and `y` down.

An image can carry its own: return a `plexure.Image`, made with `Image.from_numpy(array)`
(the node needs `@image(dims)`) or `Image.from_PIL(picture)`, and add to its `overlays`.
Or have other nodes say what to draw, with `@image(overlay=node)` or a list of nodes:

```python
import numpy as np
from plexure import Image, Rectangle, image, node

@node()
def found() -> list[Rectangle]:
    return [Rectangle(4, 4, 10, 8, label="cat")]

@node()
@image("HxW", overlay=found)
def frame() -> Image:
    result = Image.from_numpy(np.zeros((32, 32), np.uint8))
    result.overlays.append(Rectangle(0, 0, 6, 3, color="#40a0ff"))
    return result
```

- The graph has an edge from `found` to `frame`, but `frame` neither waits for `found`
  nor gets its result: a new overlay does not compute the image again.
- An overlay node returns a shape, a list of shapes or `None`. For a batch (`B` in
  `dims`) they are drawn on every image; to differ, give a list per image
  (`[[a], [], [b]]`), also as `Image.overlays`.
- `color` is `"#rrggbb"`, `"#rrggbbaa"` or a name such as `"red"`. Without one, shapes
  are colored by their labels.
- The "Overlays" checkbox of the image's tab hides them. Hovering says the labels of the
  shapes under the pointer.
- Downstream nodes get the `plexure.Image`: its `data` and `overlays`; `numpy.asarray`
  takes it too. `persist` cannot store it, and it cannot be sent to browser nodes.
- `@image(overlay=...)` also works for nodes returning PIL images, without `dims`.

### Plots

Return a matplotlib figure or a plotnine plot, annotated as such:

```python
import pandas as pd
from plexure import node
from plotnine import aes, geom_line, geom_point, ggplot, labs

@node()
def squares(count: int = 20) -> ggplot:
    data = pd.DataFrame({"n": range(count), "square": [n * n for n in range(count)]})
    return ggplot(data, aes("n", "square")) + geom_line() + geom_point() + labs(title="n²")
```

A composition of plotnine plots (`p1 | p2` beside, `p1 / p2` stacked) is returned the same
way, annotated `plotnine.composition.Compose`, and shown like a plot:

```python
import pandas as pd
from plexure import node
from plotnine import aes, geom_histogram, geom_point, ggplot
from plotnine.composition import Compose

@node()
def overview(count: int = 50) -> Compose:
    data = pd.DataFrame({"x": range(count), "y": [n % 7 for n in range(count)]})
    scatter = ggplot(data, aes("x", "y")) + geom_point()
    histogram = ggplot(data, aes("y")) + geom_histogram()
    return scatter | histogram
```

plotnine needs pyarrow to plot Polars data frames.

#### @plot(backend=None, resolution=None, interactive=None)

Chooses how the plots a node returns are shown, also those inside a dict, list, tuple or
model. It goes below `@node()`. Plots are interactive by default (see "Interactive
plots"); `interactive=False` shows a picture instead, which these describe (giving one
also makes it a picture). It zooms and pans, but unlike an image has no pixel tooltip:

- `backend`: `"agg"` (pixels, the default) or `"svg"`, which stays sharp at any zoom.
- `resolution`, for agg: `"figure"` (the figure's size at twice its dpi, the default),
  `"area"` (the size of the tab, laid out again when resized) or `(width, height)` in
  pixels, 50 to 8192.

```python
import matplotlib.pyplot as plt
from matplotlib.figure import Figure
from plexure import node, plot

@node()
@plot(resolution=(800, 600))
def parabola(count: int = 50) -> Figure:
    fig, axes = plt.subplots()
    axes.plot([n * n for n in range(count)])
    return fig
```

- Nodes annotated to return plots run one at a time, so they can use `pyplot`; other
  nodes should not. `plt.show()` does nothing.
- The bar of a plot's tab can switch "Interactive" off and choose the backend and size,
  kept per plot; "↺" goes back to what `@plot` says.
- In dark mode matplotlib figures use `dark_background` colours on top of your settings,
  and plotnine plots a dark theme on top of `theme_set`; a `+ theme_bw()` or other
  complete theme in a node wins. Switching runs those nodes again.

#### Interactive plots

In an interactive plot you can pan (✋), zoom (🔍, or the wheel) and rotate 3D plots, and
the figure's callbacks, widgets and animations work. Use `@plot(interactive=False)` for
plots which are slow to draw, as pictures zoom smoothly, or when the figure's own size
matters.

```python
import matplotlib.pyplot as plt
import numpy as np
from matplotlib.figure import Figure
from matplotlib.widgets import Slider
from plexure import node

@node()
def wave() -> Figure:
    x = np.linspace(0, 10, 500)
    figure, axes = plt.subplots()
    figure.subplots_adjust(bottom=0.2)
    (line,) = axes.plot(x, np.sin(x))
    frequency = Slider(figure.add_axes((0.2, 0.05, 0.6, 0.05)), "frequency", 0.1, 5, valinit=1)

    def draw(value):
        line.set_ydata(np.sin(value * x))
        figure.canvas.draw_idle()

    frequency.on_changed(draw)
    # Keep widgets and animations referred to.
    figure.frequency = frequency  # pyright: ignore[reportAttributeAccessIssue]
    return figure
```

- The bar of the tab has "Layout" (as drawn, tight, constrained; not for plotnine) and
  "Aspect" (as drawn, equal, equal filling the area, free), which override the figure's
  for that tab only: with "Equal, filling the area" an `imshow` in a wide tab uses the
  whole width and shows more of the x range. Pictures never take them.
- Call `figure.canvas.draw_idle()` after changing the figure in a callback.
- Animate with `FuncAnimation` (keep it, e.g. `figure.animation = ...`); `blit=True` is
  much faster. Make the figure with `pyplot`.
- Interaction changes the figure the node returned, which downstream nodes also get.
- Computing the node again starts over.
- Make nodes `browser=True` for interaction without a server round trip in the web UI.

### ImGui views

A node can return a view made with [Dear ImGui](https://github.com/pthom/imgui_bundle):
buttons, sliders, tables, ImPlot plots, ImmVision images, and the rest of
`imgui_bundle`. It comes with `plexure[imgui]` (which needs numpy). Annotate the node
`-> ImGui` and return `ImGui(draw)` (`from plexure.ext.imgui import ImGui`), where `draw()` makes the widgets of
one frame. It runs in the Python process, with no window of its own: Plexure shows what
it draws in a tab like that of a plot ("Show plot", 📈).

```python
import numpy as np
from imgui_bundle import imgui, implot
import plexure
from plexure import Parameter, SetValue, bind, node, setter
from plexure.ext.imgui import ImGui

frequency = Parameter[float]("frequency", min=0.5, max=10.0, default=2.0)

@node()
@bind(value=frequency, set_frequency=setter(frequency))
def controls(value: float, set_frequency: SetValue[float]) -> ImGui:
    def draw() -> None:
        changed, moved = imgui.slider_float("frequency", value, 0.5, 10.0)
        if changed:
            set_frequency(moved)
        if imgui.button("double"):
            set_frequency(min(value * 2, 10.0))

    return ImGui(draw)

@node()
@bind(hertz=frequency)
def wave(hertz: float) -> ImGui:
    t = np.linspace(0, 1, 500)
    y = np.sin(2 * np.pi * hertz * t)

    def draw() -> None:
        if implot.begin_plot("signal", (-1, -1)):
            implot.plot_line("sine", t, y)
            implot.end_plot()

    return ImGui(draw)
```

- `draw` is called whenever the user does something with the view. With
  `ImGui(draw, fps=30)` it is also called that often while the tab is open, for
  what moves on its own (`imgui.get_time()` is the time).
- Keep the node stateless: `draw` is replaced whenever the node runs again, so what
  should last goes into parameters. What Dear ImGui itself keeps (where windows are,
  which headers are open, a slider being dragged) is kept per node, also across runs.
- Inputs bound with `setter` (see "setter(parameter)") work in `draw`. Unlike other nodes, a view may
  set parameters it uses itself, so that its widgets can show the value they set;
  `controls` above does. That setter does not make the view wait for the parameter's
  node.
- What `draw` raises is shown above the view, which goes on.
- ImmVision (and anything else which makes OpenGL textures of its own) needs OpenGL, which
  Plexure makes without a window through EGL: on Linux with the system's `libEGL`,
  `libGL` and a driver (Mesa renders in software). Without it such widgets raise an
  error; other widgets work.
- Not (yet) supported: browser nodes, views inside dicts or lists, `plexure show` of a
  view, mouse cursor shapes, the clipboard, and modifier keys other than Ctrl.
- Builds of Plexure made without the cargo feature `imgui` (on by default) cannot show
  these views: such a node is an ordinary node whose value is not shown.
- See `examples/imgui_views.py`.

### GStreamer pipelines

A node can return a [GStreamer](https://gstreamer.freedesktop.org/) pipeline, which Plexure
draws and lets you control: the elements with their pads, the links with what was
negotiated, play, pause and stop, the messages of the bus, and the properties of an
element, which you can change while it plays. Video is not played in plexure: sinks such as
`autovideosink` open their own windows on the machine running the script. GStreamer and
PyGObject are optional, and come from nix (the `plexure` package), not from PyPI. Annotate the
node `-> Gst.Pipeline` (with `gi.repository.Gst`), or return a description as
`gst-launch-1.0` takes it and decorate the node with `@gstreamer.pipeline()` (below `@node()`,
`from plexure.ext import gstreamer`); what is bound to such a node gets the description.

```python
import plexure
from plexure.ext import gstreamer

pattern = plexure.Parameter[str]("pattern", choices=["smpte", "ball", "snow"], default="smpte")

@plexure.node()
@plexure.bind(pattern=pattern)
@gstreamer.pipeline()
def video(pattern: str) -> str:
    return (
        f"videotestsrc pattern={pattern} is-live=true "
        "! video/x-raw,width=320,height=240 ! videoconvert ! fakesink name=out sync=true"
    )
```

- Press the pipeline button of the node for its tab, then play. Clicking an element lists its
  pads and writable properties; clicking the caps of a link, or "View" at a pad, shows what
  passes there (raw video as a picture, live or frozen, and the metadata of the buffer).
  Nothing is asked of a pipeline whose tab or row is not in view.
- When something is wrong, the tab says what and where, without you reading logs. A link
  which cannot be negotiated is red, with the fields in which both sides differ and what may
  be missing (`videoconvert`, `audioresample`, a decoder...). A change of state which hangs lists the
  elements which have not arrived. Errors and warnings of the bus are listed with their
  element. Pads which lead nowhere are warned of before you play.
- A description which cannot be parsed is a warning, not a failure: what could be built of it
  is shown, with findings (a misspelled element or property with what you may have meant, a
  value which is refused with what it takes).
- Computing the node again stops its pipeline and puts the new one into the state you last
  chose, so changing a parameter keeps it playing; properties set in the tab are lost.
- The Pipelines panel (View menu) lists the pipelines of all files of the session, also of
  those not shown, with buttons for their state.
- `plexure show NODE` prints a pipeline as text, with the same checks; `-o element=PATH` adds
  an element's pads and properties and `-o play=SECONDS` plays it first.
- Plexure reads the bus itself, so your code cannot rely on getting messages from it, and
  callbacks which need a GLib main loop are not called. Browser nodes cannot return pipelines.
- Not (yet) supported: showing video as it plays, seeking, and pipelines inside dicts or lists.
- See `examples/pipelines.py`.

## Keeping results and jobs

### What a result depends on

Plexure takes a node to be **pure**, or at least predictable: called again with the same
inputs, it returns the same. Say so where that is not so.

- A node which **reads a file** takes it as a `pathlib.Path`. Plexure then looks at the
  file: when it changes, the node and what takes from it are computed again, without a
  reload, and what is in the cache for the old contents is not used. This is the way for
  a file the user may choose. A `str` is not looked at, nor is a directory.
- A node which **reads a file nobody chooses** says so in its body, with
  `plexure.track_file(path)`, just before reading it. It returns the path, so it fits any
  library: `pl.read_csv(track_file("rates.csv"))`. The file is then looked at likewise.
  It may be missing (the node runs again once it is there), or be a directory, of which
  only added and removed entries are seen. Call it from the function itself, not from a
  thread or process it starts.
- If that file **changes all the time** (a log), or the node takes long, use
  `track_file(path, watch=False)`: a change then computes nothing by itself. The result
  stays and is marked as outdated, with all computed from it, until you press 🔄
  Recompute, which also computes what is outdated upstream. Kept results from before the
  change are not used again.
- A node which would return something else another time, because it asks a server, reads
  the clock or draws random numbers, is marked `@node(pure=False)`. (With a seed which
  is a parameter, random numbers are predictable.)
- A node which **acts** on the outside world is `@node(confirm=True)`, see "Actions".

```python
import pathlib
import time
from plexure import Parameter, bind, node, track_file

data = Parameter[pathlib.Path]("data", default=pathlib.Path(__file__))

@node()
@bind(path=data)
def load(path: pathlib.Path) -> str:
    return path.read_text()

@node(cache=True)
def settings() -> str:
    return track_file(__file__).read_text()  # such as "settings.toml"

@node(pure=False)
def now() -> float:
    return time.time()
```

A node which writes the file it takes or names is computed a few times and then left alone, with a
warning. Automatic jobs do not start over when a file changes.

### Tracking a node by its value

Usually kept results are found by all that is upstream: another parameter, file or code
there, and they are computed again, even if a node on the way returns just what it did
before. Say `@node(tracked_by="value")` of that node, and what is downstream of it is found
by what it **returns**:

```python
from plexure import bind, node, track_file

@node(tracked_by="value")
def words() -> list:
    return track_file(__file__).read_text().split()

@node(cache=True)
@bind(words=words)
def longest(words: list) -> str:
    return max(words, key=len)
```

Another space in the file runs `words` again, but not `longest`.

- Use it where a node often comes to the same: loading a file, asking a server (also with
  `pure=False`: it then runs on each reload, and slow nodes after it are still kept),
  picking a few columns of a table.
- It is about the nodes downstream with `cache` or `persist`, however far; others have
  nothing kept and run again.
- They have to wait for the value, also after a restart. If the node is slow itself, give it
  `cache` or `persist` too.
- It works for what `persist` can store, enums and `Literal`s. Comparing is exact: a
  number which differs in the last digit is another value, so round where that is
  noise. For large results it takes a moment.
- 🔄 "Recompute" of the node computes what follows only if the value is another.

### Cache and database

A node's result is kept until a parameter it depends on changes. With `@node(cache=True)` every result is kept in memory, by the values of all
parameters upstream; `cache_size=10` keeps only the 10 last used. With
`@node(persist=True, version="1")` every result is also kept in a database, across reloads
and restarts.

```python
import time
from plexure import node

@node(cache=True, cache_size=10)
def slow(x: float = 1.0) -> float:
    time.sleep(0.1)
    return 2 * x

@node(persist=True, version="1")
def expensive(n: int = 1000) -> int:
    return sum(range(n))
```

- When a result is kept for the current values, it is shown without calling the function
  and without waiting for the nodes upstream, which are still computed.
- Keep a function's result only if it follows from the parameters and the files Plexure
  knows of: one reading other files or using random numbers may show an old result.
- The objects themselves are kept, not copies: do not change inputs in place.
- **A reload keeps the cache** of a node whose code, and that of everything upstream of
  it, is the same and wired the same, and whose files are unchanged: it is not computed
  again. **So a node reading something it was not told about (see "What a result depends
  on") shows its old result after saving the file, until 🔄 "Recompute".** Name the
  file with `plexure.track_file`, or say `pure=False`.
- What is kept over a reload is copied into a new Python process: plain values,
  containers of them, pydantic models, NumPy arrays, data frames and PIL images, up to
  256 MiB a result. Anything else (a figure, a model of a library, an open connection) is
  computed again, as are the results of nodes with `worker=`, `confirm=True` or
  `pure=False`, and of what takes from the last two (but see "Tracking a node by its
  value"). Failures are not kept.
- The "…" menu of such a node's row says whether the result was "computed" or came from
  the "cache" or the "database". Its 🔄 "Recompute" computes the node and everything
  downstream of it again, replacing what is kept; 🗑 "Clear stored results" removes all
  that is kept of them.

For the database:

- `version` is needed. **Change it whenever the node would return something else for the
  same parameters**: its code, a helper, a library or a data file changed. Plexure does
  not notice that, also not in nodes upstream without a version (the node's "…" menu
  lists them). Each version has its own table.
- `version="auto"` has Plexure notice it instead: results are found while the code of the
  node and of everything upstream (with the modules of the project and the versions of
  installed packages it uses), the wiring and the files are the same. So an edit, a
  refactoring or an upgrade may discard results which took long, and what goes unnoticed
  (see "What a result depends on") does not. All versions of the code are in one table,
  with the version as a column; 🗑 "Outdated" in "View" > "Database" or
  `plexure database prune TABLE` deletes the rows of other versions. A node with
  `pure=False` upstream keeps nothing, unless a node between them has
  `tracked_by="value"` (or it has itself).
- Explicit parameters upstream need names, different from each other. Browser nodes
  cannot use it.
- The database is `--database FILE` of `plexure ui|web`, else `$PLEXURE_DATABASE`, else a
  file below `~/.local/share/plexure/db/` (`$XDG_DATA_HOME`): one per script, shared by
  clones of a git repository with the same `origin`. The "…" menu shows its path.
- For `float`, `int`, `bool` and `str` results, 💾 "Show stored results" in the node's menu
  shows all stored results of its current version as a table: the parameters, the versions upstream and
  `result`.
- Rewiring what is upstream of a node, or changing its inputs, without changing its
  version disables its database, with a warning in its menu. Change the version then, or
  🗑 "Clear stored results" (`plexure clear NODE`): that deletes the table of the current
  version with all its rows and files and starts a new one, so the node keeps its results
  again.
- Old versions stay in the database. The **Database** panel (View menu; `plexure
  database`) lists all its tables: of every version of every `persist` node, also of
  other scripts sharing the database, of metadata and their archived copies, with rows,
  the size of their files and whether the file uses them. It deletes tables of results
  which are not in use, with their files (`plexure database drop TABLE`); the tables of
  the file's nodes are cleared instead. Tables of metadata are only archived or
  migrated; an archived copy can be deleted (after a confirmation). In the web UI only those
  who may change the root may change the database.

### Jobs: filling the cache and the database

A **job** computes nodes which keep results (`cache` or `persist`) for many values of
their parameters, in the background, without changing the values of the inputs: for
every combination of the values given. Choose "🔁 Job…" in the "…" menu of such a
node, or "New job" in the **Jobs** panel (View menu):

- tick the nodes to compute (only those keeping results are offered; what is upstream
  is computed as needed);
- give some of their parameters values: a list (`1, 2, 5`), a range of numbers (from,
  to, step; the end is included if a step hits it), all choices of a `bool`, enum or
  `Literal`, or the recent values; the others have the values of the job's scope (below).
  The last one changes fastest. The editor says how many combinations there are,
  or what is wrong (a value the limits refuse, say);
- every `@node(confirm=True)` the job would run, also on another branch of a
  conditional binding, is listed: tick it to have it run in every combination without
  asking. A job does not start before all are ticked;
- the **scope** of the job (a choice once there are several scopes; the scope shown when
  you make the job): the combinations take every value they are not given from it and the
  scopes above it. A job run once keeps the values its scope had when it started; an
  automatic one starts over when the scope, or one above it, gets other values (not for the
  parameters it gives values itself). A scope a job uses cannot be deleted;
- "At once" is how many combinations are computed at the same time (1);
- "Start" runs it once. Ticked "Automatic", "Save" keeps it with the file instead (in
  its database of results, so the command line has it too): it
  runs whenever the session is idle, again after a reload, a 🔄 or 🗑 of what it
  computes, and after a restart, computing only what is missing.

A job gives way to you: it starts only when nothing you look at is being computed,
and while something is, it starts no new combinations (those started finish). What is
already kept costs nothing, so going over the combinations again is quick. The panel
shows how far each job is, which combinations failed and why, and pauses, cancels,
edits or deletes them; the Runs panel marks the runs of jobs with 🔁.

From the command line, `plexure job NODE[,NODE] NAME=VALUES...` runs one once, with
values separated by commas, `START:STOP:STEP`, or `*` for every choice (`--parallel N`,
`--confirm NODE` for each node to be confirmed, after asking the user; `--yes` for more
than 1000 combinations; `--scope PATH`, made if missing, for the scope the values come from,
else `Default`). `plexure job` lists the jobs, `--cancel ID` ends one, and `--save` keeps the job
with the file as an automatic one. `plexure job run ID` runs a listed job again from its first
combination, `plexure job pause ID` and `plexure job resume ID` pause and resume it.

```sh
plexure job fit threshold=0.1,0.2,0.5 size=8:32:8
plexure job fit --scope Sweep threshold=0.1,0.2   # the other values are those of Sweep
```

#### Copying images and plots

"Copy" in the bar of an image or plot tab (or "Copy image" in the tab's context menu) puts
the whole picture on the clipboard, without overlays, to paste into a document or slide. A
plot is copied as it is drawn: for a sharper one of an interactive plot, make the tab larger,
or turn "Interactive" off and choose a fixed size. In the web UI the browser allows this only
over HTTPS or on `localhost` (a forwarded port counts).

#### Exporting images, plots and tables

A job can also write the images, plots and tables it computes to files. In the job editor, the
**base directory** is the root unless you choose another with "Folder…". Every ticked
node which gives an image, plot or table has a checkbox "Export", and a field for the pattern
of its files, relative to the base directory, such as
`{node}/threshold_{threshold}.png` (click a placeholder button under the field to put it
in at the cursor; below it is the whole path of the first file). `{threshold}` is the value of the parameter with that
label in the combination (`{{` and `}}` are braces) and `{index}` the number of an image
of a batch (every image is written, so a batch needs it). Leave the field empty to use
the default, shown in grey: `{node}`, then `_{label}` for each parameter which has more
than one value in the job. The pattern may have directories with placeholders
(`{method}/f{frequency}/spectrum.png`), which are made as needed, but not `..`. Every
parameter which takes more than one value in the job needs its placeholder, in the name
or in a directory; the editor tells which one is missing. The extension chooses the
format: `.png`, `.tif`, and `.svg` for plots; for tables (Polars data frames, and 1D or 2D
arrays) `.csv` (the default), `.tsv`, `.parquet`, `.arrow` (or `.feather`), `.json`,
`.ndjson` and `.xlsx`.

A table is written whole, with all columns at full precision, whatever the tab hides or
how it formats them. CSV and TSV cannot hold columns of lists or structs. `.xlsx` needs
the package `xlsxwriter`, and an array written as Parquet, Arrow or Excel needs `polars`
to be imported by the script.

Files already as they would be are not rewritten, and a file which exists with other
contents is **not overwritten** until you say so: the job lists it as waiting, with a
confirm button (✔) for each file and "Confirm all", or a button to discard it. On the
command line, `plexure job` lists them, and `plexure job confirm ID [PATH…]` or
`plexure job discard ID [PATH…]` writes or drops them.

For one picture or table, use the context menu of its tab: "Export…" writes it once and "Add
exporter…" keeps an automatic job which rewrites it whenever it changes, both with the
values the tab shows now (those fixed in the tab, or the parameters), which stay as they
were if you change the parameters later. "Browse…" next to the file field opens the file
picker to choose the folder and the name; the placeholders are buttons under the field and
the whole path of the first file is shown below it. From the command line, `plexure job` lists the
files written. Web clients who may not change the root write below the root only.

#### Jobs in the code

A job can also be declared in the Python file, next to the nodes, with `plexure.job(name,
...)` at the top level: it is then part of the file, as the nodes are, and is listed with
the other jobs (the **Jobs** panel, `plexure job`) as one **from the code** (📄 in the
panel). It can be run, paused, resumed and cancelled there, but not changed or deleted:
change the file and reload. Jobs of the UI and the command line stay as they are, and a
saved job with the same name is listed beside it.

```python
import enum

import numpy as np

import plexure
from plexure import Parameter, bind, image, node


class Method(enum.Enum):
    FFT = "fft"
    DIRECT = "direct"


method = Parameter[Method]("method", default=Method.FFT)
frequency = Parameter[float]("frequency", default=1.0)


@node(cache=True)
@bind(method=method, frequency=frequency)
def spectrum(method: Method, frequency: float) -> np.ndarray:
    scale = 2.0 if method is Method.FFT else 1.0
    return np.sin(np.linspace(0, scale * frequency, 64))


@node(persist=True, version="1")
@bind(values=spectrum)
def peak(values: np.ndarray) -> float:
    return float(values.max())


@node()
@bind(values=spectrum)
@image(dims="HxW")
def picture(values: np.ndarray) -> np.ndarray:
    return np.outer(values, values)


plexure.job(
    "spectra",
    targets=[peak, picture],
    axes={method: plexure.ALL, frequency: [1, 2, 5]},
    exports={picture: "{method}/f{frequency}/{node}.png"},
    base="spectra",
    parallel=2,
)
```

The arguments are the fields of a job:

- `targets`: the nodes to compute (functions decorated with `@node`), as in the editor;
  `confirmed`: the nodes with `confirm=True` the job may run without asking.
- `axes`: a dict from parameters to their values, in the order the job goes over them
  (the last changes fastest). The key is the `Parameter`, or its label as `plexure job`
  names it (`"frequency"`, or `"node.input"` for an implicit parameter), also the node which
  defines a parameter. The values are a list (as you would enter them: numbers, strings,
  enum members), `plexure.Range(start, stop, step)` (the end is included if a step hits
  it), `plexure.ALL` (every choice of a `bool`, enum, `Literal` or parameter with
  `choices`) or `plexure.RECENT`.
- `exports`: a dict from nodes returning an image or plot to the path of the file, relative
  to `base` (the root by default), with placeholders as in the editor; `""` is the
  default pattern, and `plexure.Export(path, width=800, height=600)` also sets the size a
  plot is drawn at. Files which exist with other contents are not overwritten until you
  confirm them.
- `automatic=True` has it run when the file is loaded and again when what it computes is
  recomputed or cleared, like a saved automatic job; else it waits until it is started
  (the "Start" button, `plexure job run ID`). `parallel` is how many combinations are
  computed at a time.

A job of the code takes the values it does not set from `Default`, the scope the session
computes in. It is told apart by its name: after a reload the job of that name goes on
where it was if its definition did not change, and starts over if it did; one the file no
longer has goes. If something is wrong with a job (a target which is not a node, a name
which is no parameter, a path refused), the file still loads: the job is listed with the
problem and cannot be started until it is fixed. A call with arguments of the wrong type
raises, as any call does. "Duplicate" in the panel opens the editor on a copy, which is a
job of your own and can be changed.

### query: what the database has of a node

`query(node)` binds an input to all stored results of a `persist` node, as a data frame
(also `query(node, "history")`). `query(Table)` binds it to what the user entered in a
table of metadata (see "Metadata: what the user enters about what a node shows").

```python
import polars as pl
from plexure import bind, node, query

@node(persist=True, version="1")
def experiment(a: float = 2.0, b: float = 3.0) -> float:
    return a * b

@node()
@bind(experiments=query(experiment))
def summary(experiments: pl.DataFrame) -> str:
    if experiments.is_empty():
        return "no experiments yet"
    return f"{len(experiments)} experiments, best {experiments['result'].max()}"
```

- `experiments` is a data frame of what the database has of `experiment`: a column per
  parameter upstream (`a`, `b`; others as the UI names them), `<node>.version` per
  versioned node upstream and `result`. Only rows of the current version of
  `experiment`. It can be empty, with the same columns: handle that.
- Only `persist` nodes returning `float`, `int`, `bool` or `str` can be queried.
- `summary` does not wait for `experiment` and does not get its parameters. It runs
  again whenever Plexure changes what is stored (a new result, 🗑).
- `cache` and `persist` work on it: results are kept by the data they were computed from,
  so the data frame must be all it reads from `experiment`.
- The library the input is annotated with is needed. Browser nodes cannot use `query`, and
  know only Polars data frames.

What can be kept depends on the return annotation:

- `float`, `int`, `bool` and `str`: in the database itself.
- Data frames of Polars, pandas and PyArrow: a Parquet file, written by their own library.
- `np.ndarray` (or `numpy.typing.NDArray[...]`): an NPY file, or with `@image` a TIFF.
- `PIL.Image.Image`: a TIFF file.
- dicts, lists, tuples and pydantic models: a JSON file. Arrays, data frames and images
  inside are files of their own.

```python
import numpy as np
from plexure import image, node

@node(persist=True, version="1")
def samples(n: int = 1000) -> np.ndarray:
    return np.random.default_rng(0).random(n)

@node(persist="compress", version="1")
@image(dims="HxW", vmin=0, vmax=1)
def noise(size: int = 64) -> np.ndarray:
    return np.random.default_rng(0).random((size, size))

@node(persist="inline", version="1")
def summary(n: int = 10) -> dict:
    return {"n": n, "squares": [i * i for i in range(n)]}
```

`persist` says how:

- `True`: as listed above.
- `"file"`: the same, for what is not `float`, `int`, `bool` or `str`.
- `"inline"`: in the database itself, for arrays (without `@image`), structured values
  and the primitive types. Arrays and data frames inside structured values stay files.
- `"compress"`: a compressed file, for arrays, images and structured values (of which
  the arrays and images are compressed).

The files are in the data storage: `--data-storage DIRECTORY` of `plexure ui|web`, else
`$PLEXURE_DATA_STORAGE`, else a directory below `~/.local/share/plexure/data/` of the
database. Replacing and clearing results removes their files; those of older versions
stay. Arrays and images need `plexure[image]`.

A result comes back as it was, or it is not stored and its row says why: other types
(sets, dataclasses, subclasses such as `OrderedDict`), figures, object arrays, PIL images
of unusual modes or of several frames, and classes defined inside functions. Of PIL
images, EXIF and other `info` besides transparency is not kept; a value used twice
inside a structured value comes back twice. Nothing is pickled.

## Advanced

### conditional(source, condition): one of several sources

`@bind(x=conditional(...))` feeds an input from one source out of several, chosen by the
value of a parameter. Only the source in use is computed, and the parameters that only
the others have do not count: change one and nothing is computed again. In the list of
parameters they are grayed.

```python
from typing import Literal
from plexure import Parameter, bind, conditional, node

method = Parameter[Literal["quick", "exact"]]("method")
corrected = Parameter[bool]("corrected")

@node()
def quick(samples: int = 100) -> float:
    return 3.0 + samples * 1e-3

@node()
def exact(samples: int = 100_000) -> float:
    return 3.14159

@node()
def correction() -> float:
    return 0.999

@node()
@bind(
    estimate=conditional({"quick": quick, "exact": exact}, method),
    factor=conditional(correction, corrected),
)
def pi(estimate: float, factor: float | None) -> float:
    return estimate * (factor or 1.0)

@node()
@bind(estimate=conditional([quick, exact, 3.0]))
def compared(estimate: float) -> float:
    return abs(estimate - 3.14159)

@node()
def size() -> Literal["small", "large"]:
    return "large"

@node()
@bind(estimate=conditional({"small": quick, "large": exact}, size))
def by_size(estimate: float) -> float:
    return estimate
```

The condition is a `Parameter`, a node returning one, or a node returning a `bool`, `int`,
`str`, an enum or a `Literal` (not flags), as the second argument or `condition=`. A node
which decides is computed first, and the branch is taken by its **result**, written as a
parameter's value would be: `true`/`false`, a number, a string, the name of an enum member
or the value of a `Literal`. What it depends on counts for the bound node, and what only
the other branches have does not. The branch is not known until the node has run, so the
bound node waits for it. There are three forms:

- `conditional(source, flag)`: the source (a node or a `Parameter`) where the `bool`
  parameter (or node) is true, and else `None`, or the default of the input. So the input is
  annotated `T | None` or has a default, like `factor` above.
- `conditional({key: source, ...}, which)`: the source of the key which is the value of
  `which`. Keys are of the type of the parameter: `str`, `int`, `bool`, enum members or
  `Literal` values. A source is a node, a `Parameter`, or a constant, which goes to the
  function as it is. A value without a key gives `None` (or the default) if the input
  allows it, and else the node fails saying so. For an enum, `Literal` or `bool`
  parameter, keys which leave a value out are refused unless the input allows `None`.
- `conditional([a, b, 3.0])`: the same, with the choice made by the user: the input
  becomes a parameter (shown as `node.input`) with the names of the nodes and parameters
  (and the values of constants) as its choices. The first is chosen at first. A dict
  without a condition, `conditional({"quick one": quick, "exact one": exact})`, does the same
  with the keys (as text) as the choices.

A node which only branches take is computed when one of them takes it, or when you open
a tab of its result or press "▶": like a lazy node, so is what only such nodes take. The
bound node, which the other nodes depend on as usual, is not lazy.

A `persist` node may have conditional inputs. A result is stored with the values of the
parameters that counted for it, and the condition: the parameters of the branches which
were not in use are empty in its row, so results of each choice are found again, also after a
restart. Change the `version` when you change a constant of a `conditional`, which is not
noticed.

### transform(source, function): a property of a source

`@bind(input=transform(source, function))` gives the input what `function` makes of what
`source` gives, so that you need no node just to take a property, such as the number of
rows of a data frame. The source is a node, a `Parameter` (or a node returning one),
`query(node)` or `conditional(...)`; annotate the input with what the function returns.

```python
from plexure import Parameter, bind, node, transform

threshold = Parameter[float]("threshold")

@node()
def readings(count: int = 5) -> list[float]:
    return [0.5 * i for i in range(count)]

@node()
@bind(
    count=transform(readings, len),
    limit=transform(threshold, lambda t: round(t, 1)),
)
def summary(count: int, limit: float) -> str:
    return f"{count} readings, limit {limit}"
```

The function runs in every run of the node, just before it is called, and its result is
not cached by itself: keep it cheap, and make a node of anything that takes time. An input
a conditional binding gives nothing (`None` or the default) is not transformed. If the
function raises, the run fails with "the transform of input `name` failed" and the error.
The graph view shows the input as `count: int · via len`, with the name of the function or
the source of the lambda. A transform cannot take another transform (compose them in one
function), a setter or the records of `query(Table)`. Changing the code of a transform of a
`persist` node, like changing its bindings, makes its stored results no longer fit: press
"Clear" or change the `version`.

### override(node, **values): a node computed with other values

`@bind(input=override(node, name=value, ...))` gives the input the result of `node` as if
those parameters had these values, whatever the user set: to compare two settings of the
same node, say, without copying it.

```python
from plexure import Parameter, bind, node, override

method = Parameter[str]("method", choices=["fast", "exact"], default="fast")

@node(cache=True)
@bind(method=method)
def series(method: str, terms: int = 100) -> float:
    count = terms * 100 if method == "exact" else terms
    return sum(1 / k**2 for k in range(1, count + 1))

@node()
@bind(exact=override(series, method="exact"), approximate=series)
def error(exact: float, approximate: float) -> float:
    return abs(exact - approximate)
```

A name is that of an explicit parameter, or `node.input` for an implicit one (as in
`override(series, **{"series.terms": 1000})`), and it has to be one the node depends on;
the value is one the parameter may have (of an enum or a `Literal` the member or its
name; within its limits), else binding fails and says why. Through such an input the overridden parameters
do not affect the node: above, `method` matters to `error` through `approximate` only, and
`series.terms` through both. An override may choose the branch of a `conditional`
upstream (its condition is a parameter like any other), but not set a parameter which a
node deciding a branch, or defining a parameter, depends on.

It is the same node with other values, not a copy: what is computed for them is shared.
Set `method` to `"exact"` above and `series` is not computed again, and results kept with
`cache` or `persist` are found by both ways. The graph view shows the input as
`exact: float · method=exact` and `plexure show` as `exact=series with method=exact`.
Changing what an input of a `persist` node overrides makes its stored results no longer
fit, like changing its bindings. `override` combines with `transform`:
`transform(override(series, method="exact"), round)`. Browser nodes cannot override.

### Selecting

Instead of typing a value, the user can select it.

#### @select(column=parameter): rows of data frames

Clicking a row of the node's table sets each parameter to the row's value in that
column. It goes below `@node()`.

```python
import polars as pl
from plexure import Parameter, bind, node, select

sample = Parameter[int]("sample")

@node()
@select(id=sample)
def overview(count: int = 20) -> pl.DataFrame:
    return pl.DataFrame({"id": range(count), "square": [n * n for n in range(count)]})

@node()
@bind(which=sample)
def detail(which: int) -> str:
    return f"sample {which}"
```

- A target is a `Parameter` or a node returning one, and not one upstream of the node.
  Nodes using the value bind the parameter as usual. Names which are not identifiers:
  `@select(**{"my column": parameter})`.
- All columns of one click are set together. A null leaves its parameter as it is. For enums and flags the column
  holds the member name.
- The selected row is highlighted until one of its parameters gets another value, and
  found again by its values when the node is computed again. ✖ above the table ends the
  highlight; the parameters keep their values.
- It also applies to data frames inside a returned dict, list, tuple or model. A table
  lacking a column, or with one of a type which does not fit, cannot be selected in; for a
  returned data frame the node warns about it.

#### Selecting stored results

The table of stored results (💾) of a `persist` node can be clicked too, without anything in
Python: a row restores the parameters it was computed with, explicit and implicit ones,
so that the node shows the stored result. `@select` on such a node adds what else the
click sets, by column of that table (`result` among them):

```python
from plexure import Parameter, bind, node, select

rate = Parameter[float]("rate")
baseline = Parameter[float]("baseline")

@node(persist=True, version="1")
@bind(r=rate)
@select(rate=baseline)
def experiment(r: float, steps: int = 100) -> float:
    return r * steps
```

- What `@select` sets must not be upstream of the node; only restoring may set those.
- A row computed with other versions upstream, or from queried data which changed since,
  says so on hovering: restoring it computes a new result.
- ✖ ends the highlight; what the click set stays.
- For other rows or columns than the table's, bind a node to `query(experiment)` and use
  `@select` there.

#### setter(parameter): plots and your own callbacks

`@bind(choose=setter(parameter))` gives the input a function which sets the parameter
(annotate it `plexure.SetValue[type]`).
Call it from callbacks of an interactive plot: picking, mouse and key events, widgets.

```python
import matplotlib.pyplot as plt
from matplotlib.figure import Figure
from plexure import Parameter, SetValue, bind, node, setter

sample = Parameter[int]("sample")

@node()
@bind(choose=setter(sample))
def squares(choose: SetValue[int], count: int = 20) -> Figure:
    figure, axes = plt.subplots()
    axes.scatter(range(count), [n * n for n in range(count)], picker=True)
    figure.canvas.mpl_connect("pick_event", lambda event: choose(int(event.ind[0])))  # pyright: ignore[reportAttributeAccessIssue]
    return figure

@node()
@bind(which=sample)
def detail(which: int) -> str:
    return f"sample {which}"
```

- `choose(value)` takes a value of the parameter's type, NumPy scalars too, or `None`,
  which changes nothing. A value the limits do not allow is marked invalid.
- It only works while handling something the user did. It raises while the node is
  computed, and from timers, animations and threads.
- Several parameters take several setters; what one event sets is applied together.
- The target is a `Parameter` or a node returning one, not one upstream of the node.
- A traceback of a callback is shown above the plot. Picking does nothing while pan or
  zoom is chosen. Highlight what was selected by changing the figure and calling
  `figure.canvas.draw_idle()`.
- Not with `persist`, `browser=True` or `@plot(interactive=False)`.
- Calling the function of the node yourself, pass any function.

### Metadata: what the user enters about what a node shows

`@metadata` declares a table of what the user enters, as the fields of a `dataclass` or
`pydantic.BaseModel`: a class label of an image, a rectangle drawn on it with a verdict,
a rating of one experiment. The table is kept in the database by the values of some
parameters, `keys`. `@image(annotate=...)` lets the user fill it in on the images of a
node, and `query(...)` gives what was saved to other nodes (see "query: what the database
has").

```python
import dataclasses
import enum
import numpy as np
import polars as pl
from plexure import Parameter, Rectangle, bind, image, metadata, node, query

framenr = Parameter[int]("framenr", min=0, max=9, default=0)

class Kind(enum.Enum):
    BLOB = 1
    SCRATCH = 2

@metadata(keys=[framenr], many=True)
@dataclasses.dataclass
class Defect:
    where: Rectangle
    kind: Kind = Kind.BLOB
    comment: str = ""

@metadata(keys=[framenr])
@dataclasses.dataclass
class Verdict:
    ok: bool = True
    remark: str = ""

@node()
@image("HxW", annotate=[Defect, Verdict])
@bind(framenr=framenr)
def frame(framenr: int, brightness: int = 40) -> np.ndarray:
    return np.full((64, 64), brightness + framenr, np.uint8)

@node()
@bind(defects=query(Defect), verdict=query(Verdict))
def summary(defects: list[Defect], verdict: Verdict | None) -> str:
    ok = verdict is None or verdict.ok
    return f"{len(defects)} defects, {'ok' if ok else 'rejected'}"

@node()
@bind(defects=query(Defect, all=True))
def per_frame(defects: pl.DataFrame) -> pl.DataFrame:
    return defects.group_by("framenr").len()
```

- **The model.** Its fields are `float`, `int`, `bool`, `str`, enums, flags and `Literal`s,
  and at most one of `Rectangle`, `Point(x, y)` and `Polygon(points)` (at least three
  `(x, y)` corners, closed; all with a `label` and a `color`, and as overlays too): where on
  the image a record is. Without one, a record is about the whole image. Fields get widgets;
  `Optional` is not supported, and the UI does not know pydantic's constraints: a value
  they refuse fails the node using it. A field without a default starts as `0`, `False`,
  `""`, the first choice or no flags.
- **`keys`** are `Parameter`s with a name, or nodes returning one (defined before the
  class; the records follow the value the node gives), which have to be upstream of every node which
  edits the table. A table without them (`keys=[]`) is one for all values. The key columns
  are not fields of the model.
- **`many`.** With `many=True` there can be any number of records for the same values of
  the keys (and, for a batch, the same image), else one: a form instead of a list, which
  the node gets as `Verdict | None`.
- **Editing.** The tab of the images has a tool for each table, "✋ Pan", and at the side
  a list of the records of the image (each as `str()` of it says), with one form under it:
  of the selected record, or of a new one of the chosen tool (its label and fields, which
  are kept for the next one; "Add" for a table without a shape). Rectangles: drag to draw
  one, or to move or resize one. Points: click to add, drag to move. Polygons: click the
  corners, close with Enter, a double click or a click on the first corner; drag a
  corner, or the middle of an edge to add one; Shift+click removes a corner. Ctrl starts a
  new shape within another. Delete removes the selected one, arrows move it (Shift: by 10
  pixels), "✋ Pan" (or dragging with another button) pans. With one record per image,
  drawing again changes it.
- **Save.** Nothing is kept for others until the user saves: 💾 "Save" (Ctrl+S) makes the
  changes, of all values of the keys, records; "Revert" drops them. What is not saved is in
  the database too, apart from the records, so that it is there after a restart: it is
  marked in the list and counted next to the buttons. Ctrl+Z and Ctrl+Shift+Z undo and
  redo what is not saved. A change does not make nodes compute again until it is saved.
- **Reading.** `query(Defect)` gives the saved records of the current values of the keys
  (which become parameters of the node querying it), as `list[Defect]`, for a batch (`B`
  in `dims`) `list[list[Defect]]`, `Verdict | None` for `many=False`, or a data frame:
  a column per key, `index` for a batch, a struct column named after the shape (`x`, `y`,
  `w`, `h`, `label`, `color` for a rectangle; `x`, `y` and `label`, `color` for a point; `points`,
  `label` and `color` for a polygon), then the other fields, choices by name. With
  `all=True` (data frames only) it gives the records of all values and no parameters.
  The node using it neither waits for the node editing the table nor gets its result; it runs
  again when what it is given changes. With `cache=True` (see "Keeping results") every save leaves one more result
  of it in memory: give it a `cache_size`.
- **Annotating with the help of nodes.** The node which edits a table can read it too, and
  take from nodes which do. That is how to have a node propose what the user then
  confirms: return the proposals as overlays (`Image.overlays`), instances of the table's
  class included. They are drawn dashed and listed at the side as `str()` of each says, so
  give the class a `__str__`. The user selects one, in the list or on the image, and
  "Copy" makes a record of it, to change and save; the overlay stays, so there is no need
  to leave out what was copied (see `examples/proposals.py`). What is not saved is told
  apart: new records `+`, changed ones `~`, removed ones `×` (crossed out until saved).
- **Kept** in the database of the script (see "Keeping results"; no `persist` or `version`
  is needed), in tables of their own named after the script and the class, with a format
  of their own. 🗑 "Clear stored results" and a new `version` leave them alone. Renaming the
  class leaves its records in the database, unused: `plexure metadata` lists such tables.
- **A changed model.** Plexure does not change what it kept for another model. If the
  fields, keys, `many` or the shape of a class are not those the records were made for, that
  table cannot be used (its editor and what queries it say so; nothing else is affected)
  and nothing is lost. Restore the model, or: `plexure metadata migrate Defect` adds new
  fields to the table (the records have their defaults), `plexure metadata archive Defect`
  puts the old records aside, in tables with `@archived@` and the time in their names, to
  start anew.
- Not for browser nodes.

### Long computations

Annotate an input with `plexure.Run` and the node gets an object for reporting progress and
for being told to stop. No `bind` is needed.

```python
import time
from plexure import Run, node

@node()
def total(run: Run, count: int = 20) -> int:
    result = 0
    for i in run.track(range(count)):  # progress bar, and a stop point per item
        time.sleep(0.01)  # the work
        result += i
    return result
```

- `run.track(iterable, total=None)` gives the items like `tqdm` does and reports progress. The
  total is `total`, else `len(iterable)` if it has one. Before each item it checks whether the run
  is to stop and then raises `plexure.Cancelled`.
- Without a loop: `run.progress(n, total=None)` (`n` is the amount done so far, `total` the
  amount to do, if known), `run.advance(k=1)` (adds to the amount done) and `run.total = N`
  (when the total becomes known). They may be called as often as you like, from any
  thread. The UI shows a progress bar and the estimated time left.
- `run.cancelled` is `True` once the run is to stop: the user pressed "Cancel" in Runs or ⏹ in its
  row, its inputs changed, or the file is reloaded or closed. `run.check_cancel()` raises
  `plexure.Cancelled` then. Check it regularly, and then return or raise: **whatever the node does
  after it got `True` is discarded**, also from the cache and database.
- A node with a `Run` input can be cancelled. For only one of the two, annotate an input with
  `plexure.SetProgress` (a function `(n, total=None)`) or `plexure.ShouldStop` (a function
  returning `bool`); a node with only `SetProgress` cannot be cancelled.
- A cancelled node has a "▶" button to run it again.
- On reload a node has 1 second to stop, on shutdown 10, before its process is killed.
- Not for browser nodes in the browser, where it is always `False`.
- To call the node yourself, pass `Run.null()`: `total(Run.null())`.

### Parameters: what a node depends on

An input annotated `plexure.Parameters` is given a read-only mapping of the values of every
parameter the node's result depends on, by the label the inputs show: for a figure's title, a
file name or a log line. No `bind` is needed.

```python
from plexure import Parameters, node

@node()
def title(params: Parameters, width: int = 3, label: str = "a") -> str:
    return ", ".join(f"{k}={v}" for k, v in params.items())
```

- Its keys are those of the explicit parameters and `node.input` for implicit ones, those
  upstream and the node's own. Values are as an input would get them (enum members, `Path`).
- Parameters not in use (of a branch of a `conditional` which is not chosen, or which a node
  left unused) are left out. Through `override(node, ...)` the overridden values are given.
- It is no parameter and no data dependency; what the result depends on is what decided its key
  already. Not for browser nodes in the browser.
- To call the node yourself, pass `plexure.Parameters({"width": 3})`.

### Confirming: @node(confirm=True)

For what should not run by accident, such as what takes hours or costs money.

```python
from plexure import node

@node(confirm=True)
def submit(samples: int = 100) -> str:
    return f"submitted {samples} samples"
```

The node shows as blocked in Runs, with a "Confirm" button (also ✔ in its row), and it
and everything downstream waits. Every call asks: after a change of an input, Recompute,
reload, or a change of the theme if it draws figures. Results found in the cache or
database are used without asking. Meanwhile open tabs keep the previous result, marked as
outdated.

An action which returns nothing needs no return annotation (only with `confirm=True`;
`-> None` is the same). Its row says "done" once it ran, and there is no tab and no
`persist`. A node bound to it is given `None`, so it runs after the action:

```python
from plexure import bind, node

@node(confirm=True)
def upload(samples: int = 100):
    print(f"uploading {samples} samples")

@node()
@bind(uploaded=upload)
def notify(uploaded: None) -> str:
    return "uploaded"
```

### Lazy nodes: @node(lazy=True)

For results which are only sometimes of interest.

```python
from plexure import node

@node(lazy=True)
def details(count: int = 3) -> list:
    return list(range(count))

@node(lazy=True)
def checksum(count: int = 3) -> int:
    return sum(range(count))
```

A lazy node is only computed when something needs its result:

- a tab showing it is open (🔍 📋 📈 🖼, also hidden behind other tabs, in any browser
  tab). The button is there before the result, going by the return annotation;
- ▶ in its row, for results without a tab such as `float` or `str`: computes it once;
- a node which is computed is bound to it. So make that one lazy too, if it should wait.

Closing a tab does not stop a run underway. Results found in the cache or database are
shown without any of this. `query()` does not need a node, and a node returning a
`Parameter` cannot be lazy.

### Disabling: @node(disable=True)

A node which is disabled is not computed, and neither is what takes its result.

```python
from plexure import bind, node

@node()
def measured() -> int:
    return 3

@node(disable=True)
@bind(value=measured)
def upload(value: int) -> str:
    return f"uploaded {value}"
```

`disable=True` cannot be undone outside the code. Without it, any node can be disabled and
enabled: "Disable" in its menu (graph or outputs), or `plexure disable NODE` and
`plexure enable NODE`. That is kept with the file, across reloads and restarts, and holds
for every scope.

Disabled spreads downstream, but only along what is in use: a `conditional` which takes
another branch is not affected, nor is a node which only has an overlay or metadata from
the disabled one, or queries its history. Tabs keep what they showed, faded. A parameter
which only disabled nodes take is grayed. A node which still lacks the value of a parameter
is faded in the same way. Jobs which need a disabled node fail and say which.

A node with an input which is to be connected and is not (see "Libraries of nodes") is
disabled too, and says "not connected".

### Libraries of nodes

A file which calls `plexure.library()` before its nodes is a library: its `@node()`
functions are not in the graph, and it is not opened by itself. `plexure.Input()` marks an
input which whoever uses the node connects; it is no parameter.

```python
# signal_tools.py
import plexure

plexure.library()

@plexure.node()
@plexure.bind(data=plexure.Input())
def centred(data: list) -> list[float]:
    mean = sum(data) / len(data)
    return [value - mean for value in data]

@plexure.node()
@plexure.bind(signal=centred)
def energy(signal: list, scale: float = 1.0) -> float:
    return scale * sum(value * value for value in signal)
```

`node.with_inputs(**inputs)` makes a node of the graph of it, with the inputs bound to
anything `bind` takes. It brings everything upstream of it inside the library: nodes,
parameters and the rest.

```python
import signal_tools

import plexure

@plexure.node()
def recording(samples: int = 5) -> list:
    return list(range(samples))

@plexure.node()
def reference() -> list:
    return [1, 1, 1]

# `signal_tools.energy`, and `signal_tools.centred` upstream of it.
energy = signal_tools.energy.with_inputs(data=recording)
# Takes the same from the library, so shares `signal_tools.centred`.
scaled = signal_tools.energy.with_inputs(
    data=recording, scale=plexure.Parameter[float]("scale"), name="scaled"
)
# Connects it otherwise, so gets its own: `other.centred`.
other = signal_tools.energy.with_inputs(data=reference, name="other")

@plexure.node()
@plexure.bind(a=energy, b=other)
def ratio(a: float, b: float) -> float:
    return a / (b or 1.0)
```

- A node is called like its function, after the module: `signal_tools.energy`. A second use
  has to say its own with `name=`. Names of nodes are unique in a file.
- An input given to `with_inputs` is that input of the node used, and every
  `plexure.Input()` of that name upstream of it. One left unconnected is no error: the node
  is disabled.
- Uses share an upstream node as long as nothing it takes differs. A use which needs its
  own gets a copy called after its `name=`, as `other.centred`.
- Binding an input to a node of a library as it is, without `with_inputs`, is refused.
  Inside the library its nodes are bound to each other as usual, and a library can use
  another with `with_inputs`.
- A library can lie beside the script, where it is watched like any module of the project,
  or be installed, which is not watched.
- `with_inputs` works on any node, to have it a second time with other inputs:
  `double.with_inputs(value=other, name="double_other")`.

### Showing values while debugging

```python
import plexure
from plexure import node

@node()
def fit(rate: float = 0.5, steps: int = 20) -> float:
    value = 1.0
    for step in range(steps):
        value -= rate * value
        plexure.display(value, "value")
        plexure.display({"step": step, "value": value}, f"step {step}")
    return value
```

`plexure.display(value, label=None)` shows `value` from anywhere in a node function, and
returns it, so `y = plexure.display(f(x), "f of x")` works. It is for looking inside what
a node does: show anything which can be a result (data frames, arrays, images, plots, dicts
and lists of those, plain values), as it is when `display` is called.

- Turn it on per node with "Debug display" in the node's "…" menu, in the scope Control
  shows: it holds in that scope and in the scopes and tabs below it (kept with the file),
  and not in the others, which keep using their cache. Where a scope above has it on, the
  entry is on and disabled ("on in Default/tuning"): turn it off there. Until it is on,
  `display` does nothing. Turning it on runs the node again where it is on, and what
  depends on it. Jobs never keep displays.
- Nodes (in Control) then has, under the row of such a node, "🐞 displays" and a row for
  each value it displayed: its label, its text, and a button opening a data frame, image
  or plot in a tab. The 🐞 button of that row opens a tab with all the values, named by
  their labels.
- The tab is updated as the node runs, also if it fails or is cancelled, and again when it
  runs next. Nothing is stored: after a reload it is empty until the node has run.
- A value displayed again with the same label replaces the first, so a loop shows how
  something develops. Calls without a label are named `display 1`, `display 2`... At most 25
  things are kept per run, the first ones.
- While it is on, the results of the node are not taken from the cache or the database and
  not stored there, so that the function is called.
- An array is an image if the node has `@image` with as many axes as it has; else a table (one
  or two axes) or text. Show other arrays and PIL images with `plexure.Image`. Plots are
  drawn once, not interactive.
- It only works on the thread of the node, not in threads the function starts.

See `examples/display.py`.

### Named workers

All nodes of a file run in one Python process, so a crash of one (a segfault in a native
library) takes everything with it. Give a node another worker to keep it apart:

```python
from plexure import bind, node

@node()
def sizes(count: int = 3) -> list:
    return [320 * (i + 1) for i in range(count)]

@node(worker="risky")
@bind(values=sizes)
def total(values: list) -> int:
    return sum(values)
```

Nodes of one name share a process. Results are copied between workers: plain values,
containers, pydantic models, NumPy arrays, Polars data frames and PIL images. Other
objects, such as a `Gst.Pipeline`, cannot be, so nodes passing those on need the same
`worker`. Each worker imports the whole file. If a named worker exits, its nodes fail and
the others go on; change a value or recompute to run them in a new one.

### When a node does not finish

A node has no time limit: it may run for hours. If one stays running which should not,
"Diagnose" in the Runs tab (or `plexure diagnose`) makes a report: the state of every
node and run, the last messages between Plexure and Python, and where every thread of
the Python worker is, with the thread of a run named after its node. "Copy report" puts
it on the clipboard to pass on; it has names and lines of your code and nothing is sent
anywhere.

If the worker does not answer (a native library may keep Python to itself), Plexure asks
it for its stacks with a signal, and you can do so yourself: `kill -USR1 PID`, with the
process id the report has, prints them to the terminal Plexure was started from.

`--max-runs 1` (or "Runs at once" in the session settings) computes one node at a time,
which tells whether a hang needs two. `examples/fan_out.py` has many nodes working on one
data frame at once.

### Nodes in the browser

With `@node(browser=True)` the web UI computes the node in the browser, with Pyodide:
for quick filtering and plotting of what the server computed. The native UI ignores it.
Get Pyodide, which Plexure does not distribute, once (the nix package includes it):

```sh
plexure pyodide fetch    # from Pyodide's distribution on jsDelivr
```

It is checked against pinned hashes and kept in `~/.cache/plexure/pyodide`
(`$XDG_CACHE_HOME`); after that no internet access is needed. This does not use the
index settings of pip or uv: choose a mirror with `--url` or `PLEXURE_PYODIDE_URL`. To
download yourself (such as on another machine), `plexure pyodide fetch --show-urls` prints the links;
put the files into one directory and run `plexure pyodide fetch --from DIRECTORY`. There
you may leave out packages your scripts do not import (you are warned; keep the other
files, and what a package depends on), and use other versions of Pyodide or its packages: you are warned about those which
are not semver compatible with the pinned ones (or built for another ABI), but they are
taken. They may not work. Fetch
again after upgrading Plexure. Restart or press "Reload" after fetching.

```python
from plexure import bind, node

@node()
def squares(count: int = 1000) -> list:
    return [n * n for n in range(count)]

@node(browser=True)
@bind(values=squares)
def large(values: list, least: int = 100) -> int:
    return sum(value >= least for value in values)
```

- Only browser nodes can be bound to a browser node. They cannot be shown by a plugin
  (such as `plexure.ext.imgui.ImGui`) or set parameters (`select`, `setter`).
- The browser imports the whole file, and the modules it imported from its directory, so
  anyone who can open the page can read them. Import what only the server has (such as
  torch) inside the functions using it. There are no data files in the browser.
- Available there: NumPy, Pillow, Polars 1.33, pydantic and matplotlib; not plotnine.
- Inputs from other nodes can be: `None`, numbers, `bool`, `str`, `bytes`, lists, tuples,
  dicts, enums, named tuples, pydantic models, NumPy arrays, Polars data frames and PIL
  images, up to 256 MiB.
- Each browser tab computes these nodes itself, one at a time. `print` goes to the
  browser console.
- The graph marks them with the Pyodide logo.
- The session settings (⚙) choose for all tabs: Pyodide off (the server computes these
  nodes like any other), one worker (default) or two. Reloading restarts Python in the
  browser; the second, spare worker makes that quick, for a few hundred MB more memory
  per browser tab.
- In the browser, Polars cannot export filtered or sorted string columns with
  `compat_level=pl.CompatLevel.oldest()`.

### Other functions

- `plexure.graph()`: the graph defined so far, as plain data (`nodes`, `parameters`).
- `plexure.clear_graph()`: removes all nodes, parameters and jobs.
- `plexure.jobs()`: the jobs the file declared with `plexure.job`, as plain data.

## Command line

A session which stays in the background lets you, or an AI agent, give parameters
values and read results one command at a time. Nothing is shown in a window.

```sh
plexure start model.py          # import it and say what there is
plexure set scale=2 fit.degree=3
plexure show fit                # wait for it and print its result
plexure status                  # parameters, nodes and how they are
plexure stop
```

### Working on a graph as an AI agent

1. `plexure sessions`: the user may have the file open in a UI already. Commands then
   act on what they see, so say what you change.
2. Else `plexure start FILE`. Read what it prints: the parameters, and how each node is.
3. Edit the file and run `plexure status`: it is loaded again, and parameter values stay.
4. `plexure set NAME=VALUE ...`, then `plexure show NODE` for each result you need. Open
   the PNG file of an image or plot to look at it.
5. When a node fails, `show` it for the traceback, and `plexure logs`.
6. `plexure stop` once done with a session you started.

Do not use `plexure ui` or `plexure web` to compute: they run until closed.

### Commands

- `start FILE` also takes `--database`, `--data-storage`, `--max-runs N` (how many nodes
  are computed at once, 2: see "Computation") and `--idle-timeout MINUTES` (240; 0 is
  never): a session ends after that long without commands or runs. A file which fails to
  import keeps its session, so fix it and go on.
- `diagnose` prints what the session and its Python worker are doing: see "When a node
  does not finish".
- `set NAME=VALUE...` names parameters as `status` lists them, or as `node.input`. It
  sets all at once, or nothing if a name or value is wrong. A value cannot be taken
  away. It waits for what is computed and prints the status. The values go into
  the scope `Default` (see `scope` below), or `--scope PATH`, made if it is missing,
  where nothing is computed until something shows it.
- Values are typed as in the UI: `true`/`false`, the names of enum members and choices,
  flags separated by `|`.
- `show NODE` prints the result of a node, or the traceback if it failed, and computes
  lazy ones. Long results are shortened without `--full`.
- `show NODE --with NAME=VALUE` (repeat it for more) computes the node with those
  values instead of the session's, and prints the same. The session's values and
  results do not change, and what does not depend on the values given is not computed
  again. Use it to compare a few values without changing what the user sees.
- `show NODE --scope PATH` computes it with the values of that scope, which has to be
  there, and `--with` values are put below it.
- `scope` lists the scopes of the file: named sets of values in a tree, like
  directories (`Default`, `Default/tuning`, `Sweep`). A scope sets some parameters and
  takes the others from the one above it, then from the default of the parameter.
  `scope create PATH`, `scope rename PATH NAME`, `scope move PATH TO` (`/` is the top;
  it then takes the values of its new parent) and `scope delete PATH` change the tree.
  They are kept with the file, so a session started again has the values set before.
- Of a data frame `show` prints rows: `--rows` (20), `--offset`, `--sort COLUMN` and
  `--desc`.
- An image or plot is written to a PNG file whose name `show` prints, or to
  `--png FILE`; open it to see it. `--index` chooses one of a batch. `vmin`/`vmax` are
  applied, overlays are not drawn.
- Dicts, lists and the like are printed as text. `--tree` lists their parts, numbered,
  and `--at 1.0` shows a part by those numbers, also a data frame or image inside.
- `logs` prints what `logging` recorded (`--node`, `--level warning`, `--tail 50`),
  `runs` the runs which ended, with their parameter values and duration, those
  underway, and those still to start: queued for a place, or waiting for a node upstream.
- `wait [NODE]` waits for a node or all. `reload` imports the file again; other commands
  do that by themselves when the file changed, but not for modules it imports.
- Waiting ends after `--timeout SECONDS` (60), and computing goes on.
- `--json` prints the same as JSON (not `stop`).
- `sessions` lists the sessions. A command is for the only one of a file below the
  current directory, else name it with `--script FILE` or `--session ID`. `stop --all`
  ends every one.
- Exit codes: 0 done, 1 an error (also a file which fails to import), 2 wrong
  arguments, 3 a node (for `set` and `wait`: any) failed or was cancelled, 4 `show` has no result (a parameter is
  unset, or the node has to be confirmed), 5 still underway. `status` is 0 whatever the
  nodes are like.
- The session imports with the `$PLEXURE_PYTHON` and virtual environment it was started
  with. What nodes print goes to the file `start` names.
- A UI (`plexure ui` or `web`) takes the same commands: when one shows the file, they
  are for it, and `start` starts nothing. What you set shows up there. A command never
  switches the file a UI shows, `stop` never closes one, and a changed file is
  loaded by the next command whatever its session settings say. A web server without a
  browser holds nodes with parameters until one has opened the page or you `set` a
  value; its `browser=True` nodes are computed in browsers, so not available here.
- `plexure web --attach` has a session which is there serve the web UI as well, and
  prints its address (`--port`, 8080; `--host`): watch an agent's session in a browser,
  or the native UI and a browser on the same results. Name the session with `--script`
  as `web --attach FILE`, or with `--session`. Both show one file, so choosing another
  in either does so for both. `browser=True` nodes are then computed by the session, not
  in the browser, and the server ends with the session.
- `confirm NODE` confirms the call of a `@node(confirm=True)` node which the node
  waits for. **An AI agent must ask the user first**: the confirmation is theirs to give.
  An input which overrides parameters can ask for a call of its own, with other values:
  confirm it by the same name, after the node's own if that waits too.
- `cancel NODE` asks its run to stop (it needs an input annotated `Run` or `ShouldStop`), `resume NODE` runs it again,
  `recompute NODE` computes it and what depends on it anew. `clear NODE` removes what is
  stored of it and of what depends on it, in the database and in memory; what is shown
  stays.
- `status` says of a done node whether its result came from memory or the database
  (`done (from the database): ...`), which branch each conditional input takes
  (`in use: exact`), and why a `persist` node keeps nothing in the database.
- `history NODE` prints the stored results of a `persist` node, with the options of
  `show` for data frames. `annotations NODE` prints the records of the tables of
  metadata its images have, for the current values; they cannot be changed from the
  command line. `metadata` lists the tables of metadata of the file (and those in the
  database which it has no use for), with their records and what is not saved, and why
  one cannot be used; `metadata migrate NAME` and `metadata archive NAME` deal with one
  whose model changed (see "Metadata").
- `database` lists every table of the database of the file, with rows, the size of its
  files and whether the file uses it; `database drop TABLE` deletes a table of results
  the file does not use (see "Keeping results").
- `job NODE NAME=VALUES...` computes nodes which keep results for every combination
  of values, in the background (see "Jobs"); `job` lists them, `job --cancel ID`
  ends one; `job run|pause|resume ID` runs a listed job again and pauses or resumes it
  (a job the file declares is started so). Prefer it to many `show --with` for more
  than a few values.
