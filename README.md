# plexure

A Python library written in Rust ([PyO3](https://pyo3.rs) + [maturin](https://www.maturin.rs)), built with Nix ([Blueprint](https://github.com/numtide/blueprint) and [Crane](https://github.com/ipetkov/crane)).

## Usage
- `nix develop`: Enter the development shell (Rust 1.100, Python, maturin, uv, just).
- `just`: List the recipes of the `justfile`.
- `just run`: Inside `nix develop`, build what changed with cargo and serve the web UI, with the file browser showing the examples.
- `nix build`: Build the Python module (`result/lib/python*/site-packages/plexure.abi3.so`).
- `nix fmt`: Automatically format all files.
- `jj fix`: Automatically format modified files (when using Jujutsu).
- `nix flake check`: Run all checks (clippy, cargo test, pytest, VM tests).
- `cargo test`: Run Rust tests (inside `nix develop`).
- `maturin develop`: Build and install into a virtualenv (inside `nix develop`).

## Project Structure
- `src/lib.rs`: Rust source / Python module definition.
- `pyproject.toml`: Python packaging (maturin).
- `tests/`: Python tests.
- `nix/package.nix`: Package definition.
- `nix/devshell.nix`: Development shell config.
- `nix/modules/`: NixOS modules.
- `nix/checks/`: clippy, cargo test, pytest and VM integration tests.

## Licenses
plexure is MIT licensed. The notices of what it includes are generated with `cargo-about`
at build time; see **Help → About plexure** in the UI, or
`plexure/THIRD_PARTY_LICENSES.txt` in the installed wheel.

## Python packages
plexure is published to the PyPI registry of Forgejo Packages (a private registry), not to PyPI:

- **Dev snapshots** `X.Y.Z.devN`: every state of `main` which passes the checks, N being the
  number of commits. Only the last 5 are kept.
- **Releases** `X.Y.Z`: all are kept. There is none yet.

Only x86_64 Linux wheels are built for now (for every Python >= 3.11).

### Using it with uv
Downloading needs no token. In the `pyproject.toml` of your project:

```toml
[project]
dependencies = [
  "plexure>=0.1.0.dev0",
]

[[tool.uv.index]]
name = "forgejo"
url = "https://forgejo.example.org/api/packages/OWNER/pypi/simple/"
explicit = true # only for the packages sent here below

[tool.uv.sources]
plexure = { index = "forgejo" }
```

- `>=0.1.0.dev0` allows dev snapshots; to use releases only, leave it out. Avoid
  `--prerelease allow`, which allows pre-releases of every dependency.
- `uv lock --upgrade-package plexure` takes the newest. `uv.lock` names an exact version,
  and a dev snapshot is gone after 5 newer ones, so upgrade then, or use a release if it has
  to stay installable.

Without a project, for instance to try the newest snapshot:

```sh
uvx --index https://forgejo.example.org/api/packages/OWNER/pypi/simple/ \
  --from 'plexure>=0.1.0.dev0' plexure web
```

### Building and publishing
`nix build .#plexure-wheel` builds a manylinux `abi3` wheel (`cp311-abi3`, no compiler
needed on install) and an sdist into `result/`. The wheel also bundles the `plexure`
executable (CLI, `plexure ui`, `plexure web`) and installs a `plexure` console script that
launches it; the sdist contains only the library.
`nix flake check` installs that wheel offline and runs the Python tests against it.
The wheel also has what nodes run in the browser need apart from Pyodide: plexure built for
it and the pinned hashes of Pyodide's files. Pyodide itself is not distributed; users get it
with `plexure pyodide fetch` (see `plexure docs`).

CI publishes with `scripts/publish.py`, using the Actions secret `PACKAGES_TOKEN` (an access
token with the `write:package` scope). To release, push a tag `vX.Y.Z` matching the version
in `Cargo.toml`. Then raise that version (also in `Cargo.lock`): dev snapshots of a released
version count as older than the release.

## Compute graphs
The user documentation comes with plexure: `plexure docs`, or **Help → Documentation** in
the UI (source: [`python/plexure/guide.md`](python/plexure/guide.md)).

```python
from plexure import node, bind, Parameter

@node()
def compute() -> int:
    "Some very complex computation"
    return 42

@node()
@bind(value=compute)
def answer(value: int) -> str:
    return f"The answer is {value}"

scale = Parameter[float]("scale")  # explicit parameter, shareable between nodes

@node()
@bind(x=scale)
def double(x: float) -> float:  # inputs without a bind are implicit parameters
    return 2 * x

import plexure
if __name__ == "__main__":
    plexure.show()      # native UI; plexure.show(web=True) serves the web UI
```
A complete example is in `examples/basic.py`, and `examples/caching.py` shows how much
faster cached and persisted results are. `examples/persistence.py` keeps data frames,
arrays, images and structured data across restarts. `query` gives a node what the database has of another one: everything
stored of a `persist` node, as a data frame (`@bind(runs=query(experiment))`, see
`examples/queries.py`), or what the user entered about images in a table declared with
`@metadata` (`@bind(boxes=query(Box))`, see `examples/annotations.py`; `examples/proposals.py`
has a detector propose boxes which the user takes over, corrects and saves). The full
behaviour is described in `docs/specification.md`.

Parameter and return annotations are required, `@bind` goes below `@node()`, and the graph
must stay acyclic.

A node's result is kept until what it depends on changes. `@node(cache=True)` keeps every
result in memory, by the values of the parameters upstream, and `@node(persist=True,
version="1")` keeps them across restarts: `float`, `int`, `bool` and `str` in an SQLite
database; Polars data frames (Parquet), numpy arrays (NPY, or TIFF with `@image`), PIL
images (TIFF) and dicts, lists, tuples and pydantic models (JSON) in files beside it.
`persist="compress"` compresses the files of arrays, images and structured data, and
`persist="inline"` keeps arrays and structured data in the database itself. Change `version`
whenever the node would return something else for the same parameters: plexure does not
notice. `--database` and `--data-storage` say where all this goes (by default below
`~/.local/share/plexure/`). Storing arrays and images needs `plexure[image]`.

`plexure ui` and `plexure web` take an optional Python file, e.g.
`plexure web examples/basic.py`. Without one, pick it in the file browser, which shows the
Python files below the current directory (or `--root DIRECTORY`). The file is imported by a worker process running `$PLEXURE_PYTHON` (default `python3`), which
must be able to `import plexure`; the nix package sets it to an interpreter that can (so
`nix run . -- web examples/basic.py` just works). `plexure.show()` does the same with the
running script, so it does not work from a REPL or notebook.

A node annotated to return a `polars.DataFrame` can be viewed as a table, with sorting and
hideable columns; only the rows in view are transferred, so large data frames are fine.
Install Polars yourself or with `plexure[polars]` (the nix package includes it).

Enums, flags (`enum.Flag`) and `Literal["x", "y"]` annotations work as parameters, chosen
from a dropdown, and as outputs. See `examples/enums.py`.

Nodes can return dicts, lists, tuples and pydantic models, nested as deep as you like. "Show value" opens
them as a tree, in which data frames and images can be opened too. See
`examples/structured.py`.

Nodes can also return images: `PIL.Image.Image` is shown as is, and arrays (numpy, torch,
jax, ...) when asked for with `@image`, given the order of their axes:
```python
@node()
@image(dims="BxHxWx3", vmin=0, vmax=255)  # below @node()
def img() -> np.ndarray: ...
```
Images can be zoomed and panned, hovering shows pixel values, and batches can be stepped
through. See `examples/images.py` (`examples/overlays.py` for shapes drawn on them, `examples/annotations.py` for those the user draws); numpy, Pillow and tifffile come with `plexure[image]`.

A node annotated `-> matplotlib.figure.Figure` or `-> plotnine.ggplot` shows its plot with
"Show plot". It is interactive: it can be panned, zoomed and rotated, and the figure's
callbacks, widgets and animations work. Unchecking "Interactive" in its tab (or
`@plot(interactive=False)`) shows a zoomable picture, with a choice of backend (Agg or
SVG) and resolution. Nodes returning plots run one at a time, so they can use `pyplot`.
See `examples/interactive.py` and `examples/plots.py`; matplotlib comes with
`plexure[plot]`, plotnine with `plexure[plotnine]`.

A node annotated `-> plexure.ImGui` shows a view made with Dear ImGui (widgets, ImPlot, ImmVision),
which can set parameters; see `examples/imgui_views.py`. It comes with `plexure[imgui]`.

For AI coding agents, `plexure agent setup claude` (or `pi`) installs the documentation as
a skill of the project in the current directory; after upgrading, `plexure agent update`
writes the project's skills again.

Known problem with the nix packages (`nix run`, `nix develop`): a script that imports Polars
before numpy crashes Python (nixpkgs' Polars and numpy clash, without plexure too). Import
numpy first.

The UI computes live: fill in parameters in the input table (Enter or leaving the field)
and every node whose parameters have values runs. Only `float`, `int`, `bool` and `str`
can be entered (and enums, flags and literals chosen), and those plus data frames, images,
plots and structured values shown. Click a parameter or node, by name or in the graph, to
select it; **Highlight related** (💡) also shows what it depends on and what depends on it,
following the types of edges chosen in its settings (⚙). Drag boxes to rearrange the graph.

The UI is a set of dockable tabs: the graph and whatever you open from the outputs in the
middle, inputs and outputs on the right, running computations below and the file browser
at the side. Drag tabs to rearrange them; the **View** menu shows and hides the panels.

The file is loaded once at startup. Use the **Reload** button to load it again. The reload
settings (⚙) choose whether a change of the file highlights that button or reloads
automatically. If it cannot be imported, plexure shows the complete Python error and keeps the previous
graph working.

The 🌙 button in the toolbar switches the theme, of plots too (which runs the nodes
drawing them again).

Plexure remembers how you left things: the chosen file, parameter values, toggles, the
graph layout, the docking layout and the open tabs. After a restart only the results are computed again (but for those of `persist` nodes). The
native UI stores this in `$XDG_STATE_HOME/plexure/` (by default `~/.local/state/plexure/`),
the web UI in the browser (per address, so keep the same port). Delete that to start over.

The web UI runs your code on request, including any Python file below the root. It only
listens on localhost unless `--host` says otherwise. The root can be changed from the UI,
in the web UI only from the same machine (unless `--allow-root-change` is given).
