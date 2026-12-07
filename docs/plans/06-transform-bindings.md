# 06 Transform bindings

## Goal

A small function applied to what an input gets, so that no node is needed just to take
a property:

```python
@node()
@bind(count=plexure.transform(table, lambda df: df.height))
def report(count: int) -> str: ...
```

## Decisions

- **A transform is an attribute of the input, not a new `Binding` variant and not a
  hidden node** (discussed: it is only for getting a property). `Input::transform`
  applies to whatever the binding gives, so it works with nodes, parameters, `query(...)`
  and `conditional(...)` without new cases in the engine.
- It runs in the worker, in the consumer's run, just before the function is called.
  Its result is not cached apart; an exception in it fails the consumer's run with a
  message naming the input.
- The edge stays the edge of the binding (`EdgeKind::Data`, `Argument`, …): no new
  `EdgeKind`, as the relation is the same. The graph view labels the input.
- Keys and invalidation do not change: like the code of the consumer, the transform is
  not part of cache keys. The persist fingerprint, which has the bindings, includes the
  transform's text, so a changed transform of a stored node is a mismatch (plan 02 makes
  Clear the way out besides `version`).
- Sources allowed: a node, a `Parameter`, a node defining a parameter, `query(...)`,
  `conditional(...)`. Refused with `TypeError`: setters, `Run`/`SetProgress`/
  `ShouldStop` (they are not bound anyway), a `transform` of a `transform` ("compose
  them in one function").

## Design

- Python API (`python/plexure/__init__.py`, new `_transform.py`):
  `transform(source, function) -> Transform`. It computes `text`: the function's
  `__qualname__`, or for a lambda its source (`inspect.getsource` of the line, then
  `ast` to find the one `Lambda` node, `ast.get_source_segment`; on any failure just
  `"lambda"`), shortened to 60 characters. Then `_plexure.Transform(source, function,
  text)`.
- Typing (`_plexure.pyi` / `__init__.py`): `transform(source: X, function:
  Callable[[Any], T]) -> Transform`; the guide's code must pass basedpyright.
- `crates/plexure-py/src/lib.rs`:
  - `#[pyclass(frozen)] struct Transform { source: Py<PyAny>, function: Py<PyAny>, text: String }`.
  - In `fn bind`: a `Transform` value → handle `source` as the value itself would be
    (factor the existing match into a helper, call it on the inner value), and keep
    `(function, text)` next to the `Source` for that input.
  - Where `Input`s are built from `Bind`: set `input.transform = Some(Transform { text })`
    and store the function in a global per node and input (like `input_values` for
    `node_choices()`).
  - `node_transforms() -> list[dict[str, Callable]]` (one dict per node, by input name),
    exported like `node_choices`.
  - Any check comparing the input's annotation with the source's type is skipped when
    the input has a transform (the annotation describes the transformed value). Search
    the binding code for where `ty` of an input is compared with a `Parameter[T]` or a
    node's `returns`.
- `crates/plexure-core/src/graph.rs`: `Input::transform: Option<Transform>`,
  `pub struct Transform { pub text: String }`, serde default / skip if none.
- `crates/plexure-core/src/database.rs` (the fingerprint, `made_of`): add
  `"transform": text` to an input's entry when set.
- `python/plexure/_worker.py`:
  - at load: `self.transforms = node_transforms()`;
  - in `start`, after the arguments are gathered: for each `name, function` of
    `self.transforms[node]`, if the argument was given a value (not `absent`), replace it
    by `function(value)`. Wrap errors: `raise TypeError(f"the transform of input `{name}`
    failed") from error` so the failure shows both.
  - Browser nodes run the same code in Pyodide; nothing else to do.
- `crates/plexure-ui/src/graph_view.rs`: the input row's text gets `· via {text}`.
  `plexure show` (`command.rs`) prints it with the binding.

## Tests

- `tests/lib/test_graph.py`: the graph JSON has the transform text for a lambda and for
  a named function; refused sources raise `TypeError`.
- `tests/lib/test_worker.py`: node source, parameter source, `query(..., "history")`
  source and a conditional source each give the transformed value; an exception in the
  transform fails the run and names the input.
- `database.rs` unit test: the fingerprint changes when a transform is added.
- Guide example (run by `test_guide.py`).

## Docs

- Guide: a section on `transform` (when to use it, that it runs in every run of the
  consumer, that it is meant to be cheap).
- Spec: binding section; fingerprint section.
- Example: add a transform to an existing example (e.g. a count of rows into a text
  output in `examples/basic.py` or the data frame example).

## Out of scope

- Transforms which run where the source runs (to send less to browsers): only if needed
  later, as a hidden node.

## Done

As planned, except:
- The worker applies the transforms in `compute`, on the run's thread just before the
  function is called (`_arguments`, which also splits off positional-only arguments now),
  not in `start`: so user code does not hold up the reading of requests, runs under the
  plot lock and the node's logging like the function, and fails the run the same way.
- `query(Table)` is refused as a source too: the engine picks the form records are read
  into (`AnnotationForm`) from the input's annotation (`input.ty == DATAFRAME`), which
  with a transform describes the transformed value. Allowing it would need a special case
  in the engine, which the decision rules out.
- Sources are checked when `transform(...)` is called (the `Transform` constructor), not
  only at `bind`; refused values give `TypeError` there, as does a function which is not
  callable.
- Typing: `function: Callable[[Any], object]`, as a `TypeVar` which only appears once is a
  basedpyright warning.
- The text of a lambda comes from the whole file (`linecache`, `ast`), matching the
  `Lambda` by its line and argument names: `inspect.getsource` of a lambda in a decorator
  gives the whole decorated function.
- Also tested: `plexure show`'s text (`command.rs`) and the graph view's label (kittest).
