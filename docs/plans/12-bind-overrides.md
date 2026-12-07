# 12 Overrides in bindings

**Needs plans 09 and 06.** Decided: overrides build on contexts.

## Goal

An input can take the result of a node computed with some upstream parameters fixed in
code:

```python
@node()
@bind(exact=override(solve, method="exact"), fast=solve)
def compare(exact: Solution, fast: Solution) -> float: ...
```

`exact` gets `solve` as if `method` were `"exact"`, whatever the user set; `fast` gets
`solve` with the user's values. The graph shows that `compare` depends on `solve` twice.

## Decision

**Through contexts (plan 09), as static contexts which the graph declares**, not by
copying the nodes between `method` and `solve` into the graph.

- With contexts, `solve` under `method="exact"` is the same node with other values:
  cache keys, `persist` tables and the history of `solve` are shared with the root
  (a stored row for `method="exact"` is found by both). Copies would be other nodes
  with their own names, caches and tables.

In plan 09's terms: an override edge resolves the upstream node in a hidden child of
the consumer's context, which sets the overridden values. Contexts that agree on the
resulting values share the instance, so `solve` for `method="exact"` is computed once
whether the override, a tab or the root asks for it.

## Design

- Like transforms (plan 06), an override is an attribute of the input:
  `Input::overrides: Vec<(ParamKey, String)>` (graph), composable with `transform`
  (`transform(override(n, p=1), f)`), allowed for node bindings only (and branches of a
  conditional which are nodes: v2).
- Python: `plexure.override(node, **values)` → `_plexure.Override`. Names are resolved
  like `command::resolve_parameter`: an explicit parameter's name, or `node.input` for
  an implicit one. A name that is not in the node's parameter set, or a value its
  limits refuse, is a binding error. Values are given as Python values and stored as
  the text the parameter's editor would show (choices by label).
- Graph semantics (`graph.rs`, `graph/index.rs`, `graph/edges.rs`):
  - new `EdgeKind::Override` for an input with overrides: carries the result like
    `Data`, but its `passes` is "all but the overridden parameters". `Passes` gets a
    variant for that, and the index's parameter sets subtract the input's overridden
    keys along that edge. Then `parameter_set` of `compare` is right (it does not
    depend on `method` through `exact`), and so are keys, invalidation and demand.
  - `EdgeKind::describe` (plan 01), `group` → `EdgeGroup::Data`.
  - The keys of consumers get the override values as fixed parts (like defaults which
    are fixed: they matter, but are no columns).
- Engine (plan 09's resolution, `engine/resolve.rs`): when resolving the inputs of an
  instance in context `c`, an input with overrides takes the upstream node's instance in
  the derived context `derived(c, overrides)`: a hidden child of `c` that sets the
  overridden values, made on demand and memoized by `(c, overrides)`, dropped with `c`
  or when the graph changes. Hidden contexts have the priority of `c`, are never in
  snapshots and take no actions. Nothing else is special: wanting, scheduling, cache and
  persist go by instance.
- Persist fingerprint (`database.rs`): the input's entry has its overrides.
- Graph view: the input row reads `exact: Solution  · method=exact`.

## Tests

- Graph: `parameter_set(compare)` without `method` if only reached through the override,
  with it if also through `fast`; binding errors for unknown names and refused values.
- Engine/driver: `compare` waits for both; changing `method` in the root reruns `fast`'s
  side only; `solve(method="exact")` computed through the override is found by the root
  when the user sets `method="exact"` (cache or persist).
- Guide example.

## Docs

- Whitepaper: overrides as substitution on one edge (the parameter set of a consumer
  through such an edge); the typed graph gets the new edge kind.
- Spec: binding and edge kinds; guide: `override`.
- Example: an example comparing two settings of the same node.
