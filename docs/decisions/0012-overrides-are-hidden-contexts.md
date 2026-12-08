# 0012 Overrides in bindings are hidden contexts

- Status: accepted
- Date: 2026-12-08
- Commit: feat: overrides in bindings, an input computed with some parameters set otherwise

## Context
`@bind(exact=override(solve, method="exact"))` gives an input the result of a node as if
some upstream parameters had other values, whatever the user set.

## Decision
Through contexts (0009), not by copying nodes into the graph. An override is an attribute
of the input (`Input::overrides`, like transforms, 0006) with an edge of its own
(`EdgeKind::Override`: carries the result, passes the source's parameters less the
overridden ones). The engine takes the source from a hidden context below the consumer's
which sets the overridden values: one per (context, set of overrides), made while
scheduling (`Engine::overriding`), with its parent's priority and confirmed nodes,
never in snapshots, dropped with its parent, when no longer needed, or on a new graph.
Its instances are ordinary ones, so the source under `method="exact"` is shared with the
root, tabs and sweeps that have those values, in memory and in the database.

## Alternatives
Copies of the nodes between the parameter and the source: other nodes, with their own
names, caches, tables and history, sharing nothing.

## Consequences
- Override values are constants of the graph, like code: they are in the persist
  fingerprint, not in keys.
- For parameter sets to stay exact from the graph alone, the builder refuses overrides
  of parameters that a deciding node, a node defining a parameter or a metadata table's
  key upstream depends on, overrides in browser nodes and of inputs not bound to a node
  (conditionals were left for later).
- Runs in a hidden context count for the visible one above; confirming, resuming,
  `let_go` and `invalidate_in` reach through it (`overriding_above`).
