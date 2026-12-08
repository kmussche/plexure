# 0007 An unused optional parameter is a branch not chosen

- Status: accepted
- Date: 2026-12-07
- Commit: feat: optional parameter nodes, -> Parameter[T] | None leaves the parameter unused

## Context
A node annotated `-> Parameter[T] | None` may say that its parameter is not used with
the current settings (a channel picker for single-channel files). Inputs bound to it, the
inputs panel, keys and stored rows all had to say what "not used" means.

## Decision
An input bound to an unused parameter is treated exactly as one whose conditional chose
nothing: no second mechanism. `graph::Parameter::unused` is put into the graph by
`Graph::choose_with` like `Conditional::chosen`, its arguments become `EdgeKind::Branch`
edges, the input gets `Arg::Absent` (`None` or the Python default), parameter sets and
keys leave it out, its persist column is optional (NULL), and the UI grays it as a
parameter not in use. Inputs bound to it must accept `None` (annotated `T | None` or
with a default). The value entered is kept and used again once the node returns a
parameter. While the node runs again, the parameter keeps its last use (as limits do).

## Alternatives
Hiding the parameter: the inputs would jump. A state of its own in the engine: a second
path through keys, invalidation and persistence for what conditionals already do.

## Consequences
A parameter which may be unused cannot be the condition of a `conditional` (a condition
needs a value). Changing between used and unused invalidates what is bound to it
(`use_branches` compares the graphs). The fingerprint marks such inputs `optional`, as
columns are compared by name and type.
