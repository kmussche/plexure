# 16 `plexure.Parameters`: the values of all parameters a node depends on

## Goal
An input annotated `plexure.Parameters` (like `plexure.Run`: no `bind`, found by its
annotation) is given a read-only mapping of the values of every parameter the node's
result depends on, for code that wants them without declaring each: a figure's title, a
file name, a log line.

```python
@plexure.node()
def spectrum(signal: Signal, params: plexure.Parameters) -> Figure:
    fig, ax = plt.subplots()
    ax.set_title(", ".join(f"{k}={v}" for k, v in params.items()))
    ...
```

## Findings
- `given_by_annotation` (`plexure-py`) finds inputs annotated `SetProgress`,
  `ShouldStop` and `Run` (`Binding::Progress`/`Cancel`/`Run`): no data dependency, not
  part of fingerprints. `Run` is in `python/plexure/_types.py`.
- The parameters a node's result depends on, with the branches in use, are its
  `parameter_set` (`graph/index.rs`); its cache key and the persist columns are made
  from them, and a change of any of them already runs the node again. Through an
  override (`EdgeKind::Override`) the set has the overridden values.
- `Request::Run` gives the worker the node's arguments, not the values of its parameter
  set.

## Decisions
(By convention; nothing here needed the maintainer.)
- **Keys are the labels of the parameters** as the inputs show them; values are as the
  node would receive them (enum members, `Path`, `None` for no value), converted by the
  worker as for bound inputs. A `Mapping[str, object]`, read only.
- **Which**: the node's `parameter_set` with the branches in use, its own implicit
  parameters included; parameters not in use, and optional ones left unused, are
  absent. With an override, the overridden values.
- **No new dependency**: since the set already decides the key, Recompute and
  invalidation, nothing changes there. The input is not part of fingerprints, as for
  `Run`; the persist fingerprint has the binding (the annotation) like any other.
- Not for browser nodes in this plan unless the browser path gets the same field for
  free (Pyodide runs the same `_worker.py`).

## Design
- `_types.py`: `class Parameters(Mapping[str, object])` (read-only, `__repr__` like a
  dict); re-exported and in the stubs.
- `plexure-py`: `given_by_annotation` maps it to `Binding::Parameters`; `graph.rs`
  (`Binding`) and `graph/edges.rs` get the variant (no edge, as `Run`).
- Engine/protocol: `Request::Run` gets `parameters: Vec<(String, Option<String>)>` (by
  label, as text) for nodes with such an input, from the instance's key.
- `_worker.py`: builds `Parameters` from it with the conversions used for parameter
  values (`node_choices()` for enums and so on).

## Tests
- Python (`tests/lib`): the mapping has the labels and typed values, upstream ones too;
  a parameter of an unused branch is absent; an override shows the overridden value;
  it cannot be changed.
- Engine: a node with `Parameters` sends them in `Request::Run`; cache hit and persist
  work as for any node.

## Docs
Spec "Creating the compute graph" (inputs found by annotation), guide (an example, run
by `test_guide.py`), an example in `examples/`.

## Done
As planned, with these differences:
- The values travel as a new `Arg::Parameters { name, values: Vec<ParamArg> }` of
  `Request::Run` (not a field of the request): `ParamArg::Value` (type and text) or
  `ParamArg::Choice` (the node and input holding the Python values, indices). The worker
  (`Worker.parameters`) converts them as for bound inputs.
- The engine builds it in `next_state` (`Engine::parameter_args`) from the parameter set of the
  instance's context; waits like any other parameter value. Parameters of the node's own
  overrides (not in its set) are added with the values the override sets, for that node's
  inputs only (not those of overrides further upstream).
- The binding is `Binding::Parameters`; it stays in the persist fingerprint (as `null`), unlike
  `Run`. Not for browser nodes: no special case was needed, but it is untested in Pyodide.
- Tests: `engine/tests/parameters.rs`, `tests/lib/test_worker.py`, `test_guide.py` handles the
  new binding; example `examples/parameters_mapping.py`.
