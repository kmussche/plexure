# 03 Automatic code versions

## Goal
Plexure knows whether the code a node runs has changed, without `version=`.

## Decisions (the maintainer's)
- Every node has a code version computed from its code. Comments, formatting and
  docstrings do not change it.
- It covers the node, what it refers to in the script (functions, classes, constants,
  and the statements which change them), whole files of the project's modules it
  reaches, and the versions of the installed packages it reaches. Whole files, as
  following single functions misses registries, `getattr` and overrides.
- What cannot be followed (`eval`, `globals()`, no source) makes it the whole script.
- A module-level value is versioned by the statements which make it, not by its value.
- `version="..."` given by the user is used instead: code changes are then ignored.

## Design
`python/plexure/_version.py`, `Node::code` from the worker in the graph.

## Tests
pytest over changed sources.

## Docs
Guide and specification, "Caching and persistence".

## Done
As planned. Nodes computed with it so far: none; the next plans use it. It is kept apart from `Storage::version`, as `Node::code`.
