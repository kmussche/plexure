# 0035 Debug display is turned on in a scope and holds below it

- Status: accepted
- Date: 2026-12-10
- Commit: feat: debug display per node in a scope and below it, a row per display in Nodes

## Context
Debug display was of the main scope only (0009, 0031): the instance of a debugged node was
marked and shared with no other context, `Demand::debug` was a set of names of the UI, and
the one display per node was kept by the engine. With scopes owned by the session (0031)
a user looking at another scope, or at a tab with fixed values, could not see what a node
displayed with those values.

## Decision
- **The scope has it.** `Scope::debug` is a set of node names, kept with the scope in
  `plexure_scopes` and changed by `UiAction::SetDebug { scope, node, on }` (`Demand::debug`
  is gone). Debug display holds in that scope and every scope and tab below it.
- **The engine has a set per context, no inheritance.** `Engine::set_debug_in(context,
  names)`. The session works out the union up the tree (`ScopeTree::apply_debug`) for each
  scope context and for the contexts of clients (tabs) below them, and sets it whenever
  the tree, a client's context or the graph changes. Contexts from `FIRST_SESSION_CONTEXT`
  on (jobs) and hidden contexts never debug: `set_debug_in` ignores them.
- **Displays are kept per context and node** (`Demand::displays`), by the run of the tree
  the worker keeps them in. Contexts which resolve to the same instance and debug it share
  the run, so they receive the same `Display`. Worker trees are forgotten when no context
  uses them (`Demand::uses`).
- **The instance says which nodes are debugged upstream.** `Instance::debug` is the list
  of debugged nodes among the node and what it takes results from, not a flag: a
  non-debugged node downstream of a debugged one has the debugged one's results from a run
  which may be different from the cached one, and two contexts only share an instance if
  they would have the same upstream. A flag of the node alone let a context leave
  a node `Pending`: it saw the instance as already given while its inputs were another
  instance (found by the property tests of settling).
- **Nodes has a row per display.** `ScopeSnapshot::displays` and
  `ContextSnapshot::displays` carry them; the UI reads children of the display tree and
  shows the label, text and the button of the kind of each, then "(+N not kept)" from
  `Displayed::dropped`. The 🐞 tab of the whole tree stays.

## Alternatives
- *Inheritance in the engine* (a context walks up for debug): the engine knows the parent
  of a context but not of a scope; having the session send the union keeps the engine's
  parts independent and testable with plain sets.
- *Debug as a value of the scope's parameters*: it is not a parameter; instance keys
  would have been polluted.
- *Debugging in jobs*: displays would be kept for runs nobody looks at.

## Consequences
- Everything which reads a display takes a context (`displays_in`); `Engine::displays()`
  means the main context.
- The browser `Follower` takes its debug set from the main scope of the snapshot.
- `SCHEMA_VERSION` is 47: the UI no longer saves which nodes are debugged.
- Contexts which debug a node do not share its result with those which do not, and the
  function really runs in each distinct instance.
