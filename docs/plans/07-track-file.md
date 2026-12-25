# 07 Files a node names itself

**Needs plans 04, 05, 06.**

## Goal
A node reads a file which is not an input, and its results still follow the file:

```python
@plexure.node(cache=True)
def rates() -> pl.DataFrame:
    return pl.read_csv(plexure.track_file("rates.csv"))
```

## Decisions (the maintainer's)
- `plexure.file` goes: a file the user chooses is a `Parameter[pathlib.Path]`, which
  plan 04 already looks at; it did not fit a file which is no input.
- `plexure.track_file(path)`, called in the body like `plexure.display`, returns the
  path, so that it works with every library. No module `plexure.io` which opens files: it
  would mirror modes and encodings, and still need this for libraries which take a path.
- `DataSource` is called `TrackedData`: what a result depends on, of its node or upstream
  of it. Not `DataDependency`, as a data dependency is an edge which passes a result.
- Results in memory and rows of `version="auto"` record their files and those of their
  inputs, all of which have to be the same. A version given by hand ignores files.
- Missing files are recorded as missing; of directories, added and removed entries.

## Design
Such files are known only after the run, so they cannot be in the key: the result has
them (`Output::files`), and what is found by its key is checked.

## Tests
Engine (kept results, what is downstream, failures, changes during runs, rows), session
with real files, pytest for what the worker reports.

## Docs
Specification, guide, whitepaper, `examples/reloading.py`.

## Done
- As planned. A failed run has its files too: it runs again when one changes.
- A result being loaded from the database while its file changes is computed instead.
- Also fixed: a change of a file nothing was waiting for made the engine forget how
  often the file had changed during runs.
