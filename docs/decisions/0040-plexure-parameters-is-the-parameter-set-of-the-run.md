# 0040 `plexure.Parameters` is the parameter set of the run

- Status: accepted
- Date: 2026-12-10
- Commit: feat: plexure.Parameters gives a node the values of the parameters it depends on

## Context
Code which wants the values behind a result (the title of a figure, a file name, a log
line) had to declare each parameter as an input of its own.

## Decision
- An input annotated `plexure.Parameters` needs no `bind` and is given a read-only mapping
  from the labels the inputs show to the values as a node would receive them.
- It holds the node's parameter set with the branches in use: the set which already makes
  the cache key and the columns of `persist`, so it adds no dependency. Parameters not in
  use or left unused are absent. The node's own overrides show their values.
- The values travel as `Arg::Parameters` of the run, and the worker converts them.

## Consequences
A change of any of these parameters already runs the node again, so nothing else had to
change. Browser nodes need no special case, but it is untested in Pyodide.
