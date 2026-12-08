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

## Done

As planned in the decision (hidden contexts, results shared by instance), with these
differences:

- **No fixed parts in the consumers' keys.** The override values are constants of the
  graph, like the code of a node: memory is cleared on every reload, and the `persist`
  fingerprint has them (`"overrides": {label: value}` in the input's entry), so a
  changed override is another fingerprint. Adding them to `Key` would have changed the
  key of nothing in a given graph. `Input::overrides` is `Vec<Override { key, value }>`,
  ordered by parameter.
- **Parameter sets through the edge** are the source's computed with the overridden
  values fixed, less those parameters (`Index::parameters_under`): a conditional
  upstream whose condition is overridden takes the branch the value chooses, so its
  other branches' parameters do not count. For the sets to stay exact, the builder
  (`check_overrides`, `GraphError::BadOverride`) also refuses an override of a parameter
  which a deciding node (`conditional(..., node)`), a node defining a parameter or the
  key of a table of metadata upstream depends on (what those decide is not known from
  the graph), overrides in browser nodes, of inputs not bound to a node (conditional
  ones too: the v2 of the plan), and duplicates. A name not in the source's parameter
  set (under any branch) says which it depends on. `override` of a node returning a
  `Parameter` is a `TypeError`.
- **No `engine/resolve.rs`**: plan 09 put resolution into `engine.rs`/`instances.rs`.
  `Engine::overriding` (called by `schedule_in` after `needed`) makes, keeps or drops
  the hidden contexts (`Context::overrides`, ids from `FIRST_HIDDEN_CONTEXT` = `3 << 30`,
  between client ids and `FIRST_SESSION_CONTEXT`), one per (context, overrides), with the
  names of the sources in view, and schedules each right away so that `next_state` of
  the consumer finds the source's state. A hidden context is kept while a node of its
  parent needs it, or (in a visible parent) has a result from it, so that nothing is
  recomputed when the consumer settles; hidden ones below hidden ones only while needed,
  which keeps them from multiplying. They also go with their parent and on `set_graph`.
- Things the plan did not say: runs in a hidden context count as runs of the nearest
  visible context (Runs view); `confirm_in`/`resume_in` reach the hidden contexts below
  (a `Blocked` ticket the consumer shows is of the hidden context); `let_go` and
  `invalidate_in` of an instance in a hidden context release what took it in the
  context above (`overriding_above`), so Recompute of `solve` in any context sharing it
  reaches `compare`. Priority and confirmed nodes are copied from the parent every pass.
- `plexure show` prints the input as `exact=solve with method=exact`; the edge is
  "override" in its tooltip and among "Data" for highlighting. `Graph::same_shape`
  compares overrides (browsers' followers).
