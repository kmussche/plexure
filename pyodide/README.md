# plexure-pyodide

The files plexure's web UI needs to run `@node(pyodide=True)` nodes in the browser,
so that it works offline. Install it with `pip install "plexure[pyodide]"` rather
than directly: its version has to be that of plexure.

It redistributes, unmodified:

- [Pyodide](https://github.com/pyodide/pyodide) (Mozilla Public License 2.0), with
  CPython (PSF License);
- from the Pyodide distribution, the wheels of NumPy, Pillow, Polars, pydantic and
  matplotlib and their dependencies, each with its own license inside;
- plexure itself, built for Pyodide (MIT), with the notices of what it includes.

The sources of each are available from their projects.
