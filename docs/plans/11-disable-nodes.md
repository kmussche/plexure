# 11 Nodes can be disabled

**Needs plan 08.**

## Goal
"Disable" in a node's menu: the node and what takes its result are not computed. Their
tabs stay, faded, with what they showed. `@node(disable=True)` does the same from code
and cannot be undone in the UI.

## Decisions
- Maintainer's decision: enabled by default; disabling is kept across reloads and
  restarts; downstream is disabled too; parameters are not disabled by hand, only by
  being used by disabled nodes alone; a parameter which is unset counts as disabled in
  the same way.
- Only what a branch in use takes disables; order-only edges (overlays, metadata) do not.
- A job which needs a disabled node does not run and says why.
- Maintainer's decision: per file, not per scope.

## Design
`engine.rs` (a state like `Idle`, spread along data edges), kept by the session in the
results database like the scopes, `UiAction`, `Snapshot`, graph and outputs grayed,
`value_view::NotThere`, `plexure disable|enable`, decorator argument.

## Tests
Engine tests (spread, branches, running runs when disabled); UI and pytest.

## Docs
Spec (new section), guide, whitepaper (conditional semantics), `examples/`.

## Done
As planned, with these details:

- "A parameter which is unset counts as disabled in the same way" is read as: what needs a
  parameter without a value, and what takes from it, is shown disabled (faded) until there
  is one. The engine's state stays "waiting", and the parameter itself is not grayed.
- Disabled spreads along data, override and decision edges and from a node defining a
  parameter; history queries do not spread it, as they read what is stored.
- A job is not refused when started: each of its combinations which needs a disabled node
  fails and says which, as only its values say which branches it takes.
- What is disabled by hand is in a table of its own, `plexure_disabled`, of the database of
  results, without a change of `FORMAT`.
- Code-disabled nodes keep their entry "Enable", which cannot be clicked.
