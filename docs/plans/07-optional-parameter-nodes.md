# 07 Optional parameter nodes

## Goal

A node annotated `-> Parameter[T] | None` (or `Optional[Parameter[T]]`) may say that,
with the current settings, its parameter is not used. When it returns `None`:

- the parameter stays in the inputs panel, but is grayed out completely (its row,
  editor and value), with a hover text "not used with the current settings: `node`
  returned None";
- inputs bound to it get `None`, or their Python default if they have one;
- the value the user entered is kept, and used again as soon as the node returns a
  `Parameter` again.

When it returns a `Parameter[T](...)`, everything is as for a node annotated
`Parameter[T]` today.

Example: a node reading a file returns `Parameter[int](minimum=0, maximum=channels - 1)`
for multi-channel files and `None` for single-channel ones; the `channel` input of the
consumer then gets `None`, and the channel slider is grayed out.

## Decisions

- Grayed out like a parameter that only branches not in use take from (not
  `parameter_in_use`), so the UI has one look for "not used now". It is not hidden,
  so the layout of the inputs does not jump.
- Inputs bound to an optional parameter must accept `None`: annotated `T | None` or with
  a default, else a binding error. That is the same rule as for conditionals that may
  choose nothing (`Conditional::optional`).
- While not in use, the parameter is not part of the keys of the nodes it feeds: their
  input is fixed (`None` or the default), as for an input whose conditional chose
  nothing.
- `plexure set` on a parameter not in use is accepted and stored (it is used once the
  parameter is back), and `plexure show` says "not used".

## Design

- Binding (`crates/plexure-py/src/lib.rs`): accept `Parameter[T] | None` and
  `Optional[Parameter[T]]` as the return annotation of a node defining a parameter (find
  where `Parameter[T]` annotations are recognized for `graph::Parameter::source`). Record
  `graph::Parameter::optional: bool` (serde default false). Check inputs bound to it:
  `T | None` annotation or a default.
- Worker (`python/plexure/_worker.py`): for such a node, a `None` result gives
  `Output::parameter = null` instead of an error.
- Engine (`engine.rs` `Engine::apply`, `engine/params.rs`):
  - a defined parameter gets a state `Unused` when its node's output has no parameter
    (keep `ParamState::entered` as it is);
  - `Engine::branch` / `next_state` resolve an input bound to an unused parameter to
    `Arg::Absent`, the existing path for "nothing given" (the worker passes `None` or
    leaves the default);
  - keys (`Engine::key`, `cache.rs`), invalidation, persist and restoring rows: an
    input bound to an unused parameter is treated **exactly as an input whose
    conditional chose nothing** (decided). Find how that case goes through keys and
    `Arg::Absent` and take the same path; do not add a second mechanism;
  - when the node runs again and returns a `Parameter`, the state goes back to the
    entered value and the consumers' keys change, which invalidates as usual.
- Snapshot / UI: the parameter's entry in `Snapshot` says `in_use: false` (find how
  `parameter_in_use` reaches the UI today and reuse it), so `live_view.rs` grays out the
  whole row and disables the editor, with the hover text above. The graph view grays out
  the parameter box like inactive ones.
- Persist (`database.rs`): the parameter's column is `Column::optional` (NULL while not
  in use), as for conditionals; restoring a stored row skips the empty cell
  (`Engine::select_stored` already does).

## Tests

- Engine: the defining node returns `None` → the parameter is not in use and the
  consumer runs with an absent input; it returns a parameter → the consumer runs with the
  entered value; back to `None` → the consumer's key changes again; the entered value
  survives the round trip.
- pytest (`tests/lib/test_graph.py`, `test_worker.py`): `Parameter[int] | None` is
  accepted; an input bound to it that cannot be `None` is a binding error; the worker
  sends `parameter: null`.
- `database.rs`: the column is optional; a row stored while not in use restores
  without touching the parameter.
- kittest: the row is grayed out and its editor disabled when `in_use` is false.

## Docs

- Guide: parameter nodes, `| None`, with the example above. Spec: parameter nodes,
  persist (optional column).
- Example: add an optional parameter node to an example (e.g. a channel picker which is
  `None` for single-channel images).

## Done

As planned, reusing the path of a conditional which chose nothing. Differences:

- Where "not used" lives: `graph::Parameter::unused`, set like `Conditional::chosen` by
  `Graph::choose_with` (the generalisation of `Graph::choose`) in `Engine::use_branches`,
  from `Params::unused`, which `Engine::apply` updates. An argument of an unused parameter
  is an `EdgeKind::Branch` edge (`edges::in_use`, used by `declared` and by the parameter
  sets in `index.rs`), so parameter sets, keys, `no_branches` (`Column::optional`),
  `all_branches` and `parameter_in_use` follow without anything of their own;
  `next_state` resolves the input to `Resolved::Absent`. The snapshot's graph carries it to
  the UI (no separate `in_use` field); `Param::unused` carries it to browser engines,
  whose graph is not replaced by snapshots.
- A change between used and not used invalidates the nodes bound to the parameter
  (`use_branches` compares the graphs); otherwise it would not, as no parameter value
  changes.
- While the node runs again, the parameter stays unused (as limits stay): what is bound
  to it keeps its result, and waits if it has to run. Flipping to "used" while running
  would compute it twice each time.
- Fingerprint: an input bound to an optional parameter has `"optional": true` (only
  then), because the database compares columns by name and type, not `NOT NULL`.
- A parameter which may be unused cannot be the condition of a `conditional` (refused by
  the binding and `GraphBuilder::build`): a condition needs a value.
- `plexure status` says "not used: `node` returned None" (`ParamReport::unused_by`);
  `plexure show NODE` lists only the parameters which count for the node, and an unused
  one does not.
- Example: `window` in `examples/parameters.py` (a channel picker would need numpy); the
  guide has the channel picker.
