# plexure

A Python library written in Rust ([PyO3](https://pyo3.rs) + [maturin](https://www.maturin.rs)), built with Nix ([Blueprint](https://github.com/numtide/blueprint) and [Crane](https://github.com/ipetkov/crane)).

## Usage
- `nix develop`: Enter the development shell (Rust 1.100, Python, maturin, uv).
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

## Python package (PyPI)
`nix build .#plexure-wheel` builds a manylinux `abi3` wheel (`cp311-abi3`, works on
every Python >= 3.11, no compiler needed on install) and an sdist into `result/`.
The wheel also bundles the `plexure` executable (CLI, `plexure ui`, `plexure web`) and
installs a `plexure` console script that launches it; the sdist contains only the library.
`nix flake check` installs that wheel offline and runs the Python tests against it.
Pushing a `v*` tag runs `.forgejo/workflows/release-pypi.yml`, which uploads both to
PyPI (needs the `PYPI_TOKEN` secret). Only x86_64 Linux wheels are built for now.

## Compute graphs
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

scale = Parameter(float, name="scale")  # explicit parameter, shareable between nodes

@node()
@bind(x=scale)
def double(x: float) -> float:  # inputs without a bind are implicit parameters
    return 2 * x

import plexure
plexure.show()          # native UI (plexure.show(web=True) serves the web UI)
plexure.save_graph("graph.json")   # then: plexure ui graph.json / plexure web graph.json
```
A complete example is in `examples/basic.py`.

Parameter and return annotations are required, `@bind` goes below `@node()`, and the graph
must stay acyclic. Nodes cannot be executed yet; the UI only visualizes the structure.

`plexure ui|web` also take a Python script instead of a JSON file, e.g.
`plexure web examples/basic.py`. It is run with `$PLEXURE_PYTHON` (default `python3`),
which must be able to `import plexure`. The nix package sets it to an interpreter that can (so `nix run . -- web examples/basic.py` just works); otherwise use (for instance the dev shell's virtualenv after
`maturin develop`).

The graph is loaded once at startup. Use the **Reload** button to load it again, or tick
**Watch for changes** (or pass `--watch`, e.g. `plexure web --watch nodebook.py`) to reload
automatically whenever the file changes; the Reload button is disabled while watching. If
the script cannot be imported, plexure keeps running and shows the complete Python error
in the UI, on top of the last graph that loaded.
