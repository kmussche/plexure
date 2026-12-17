# 12 Libraries of nodes

**Needs plan 11.**

## Goal
```python
# signal_lib.py
plexure.library()                       # not opened by itself

@plexure.node()
@plexure.bind(data=plexure.Input())     # to be connected, not a parameter
def spectrum(data: np.ndarray, window: int = 64) -> np.ndarray: ...

# app.py
spec = signal_lib.spectrum.with_inputs(data=record)    # node `signal_lib.spectrum`
```

## Findings
Importing a module with nodes from beside the script works already (and is watched), but
was never a designed use. Missing: inputs which are no parameters, using a node twice,
files which are only libraries, and names: two nodes of the same name are accepted today,
although the command line, stored results and saved places find nodes by name.

## Decisions
- Maintainer's decision: `with_inputs` makes a new node each time.
- Maintainer's decision: a node with an unconnected input is shown disabled, saying "not
  connected", and is no error.
- Maintainer's decision: the name is the function's, prefixed with the library's module.
  Duplicates which are left are refused.
- Maintainer's decision: a second use of the same node has to pass `name=`.
- Maintainer's decision: only the library nodes used with `with_inputs` are in the graph.
- So binding a library node without `with_inputs` is refused, saying to use it.
- Maintainer's decision: using a node brings in everything upstream of it inside the
  library, nodes, parameters and the rest. Uses share an upstream node as long as nothing
  it takes differs; a use which needs its own gets a copy, named after its `name=`.
- Libraries beside the script and installed ones both work; installed ones are not
  watched.

## Design
The graph stays acyclic by construction: `with_inputs` adds a node (`graph/builder.rs`),
it does not change one. Importing a library declares its nodes without adding them.
The binding (`plexure-py`), disabled as in plan 11, the file
browser leaves libraries out, browser nodes get the library's sources.

## Tests
pytest of the decorator and `with_inputs`, builder tests of names, a UI test.

## Docs
Spec, guide, an example with a library.

## Done
As planned, with these details:

- The builder is as it was but for refusing duplicate names: what a library is exists only in
  the binding (`plexure-py/src/library.rs`), where a library's `@node()` is a declaration
  and `with_inputs` registers it, and what it takes from, like decorated functions. So a
  mistake in a library node shows when it is first used.
- A name given to `with_inputs` is the input of that name of the node used, and every
  `plexure.Input()` of that name upstream in the library: how a use connects what is further
  up, and so comes to need a copy of its own.
- A copy of an upstream node is called `NAME.function`. Using a node which so far only came
  with another, with the same inputs, is that node and needs no `name=`.
- `with_inputs` also works on a node of the graph; only that node is added.
- Within a library its nodes are bound to each other as they are; a library uses another's
  with `with_inputs`, which is declared, not added.
- Names are unique also without libraries: defining a second node of a name is an error. The
  two checks of the database for repeated names are gone.
- Loading a library by itself fails, saying so.
- The rows of the outputs say "not connected" and "upstream not connected: NODE".
- A node with `name=` cannot connect an input called `name`.
