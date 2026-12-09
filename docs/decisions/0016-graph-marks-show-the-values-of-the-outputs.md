# 0016 Marks on graph nodes show the values of the Outputs

- Status: accepted
- Date: 2026-12-08
- Commit: feat: marks on the nodes of the graph for cache, persist and confirm, and whether a result is there

## Context
The header of a node box showed only whether it was a browser node. Users wanted to see
what a node declares (`cache`, `persist`, `confirm`), whether a result for the current
values is there, and where it came from.

## Decision
- Marks are drawn in the header (⚡, 🗄, ✔, the Pyodide mark), taking room from the
  return type; ⚡/🗄 are strong when the result came from the cache or the database. A
  result that is there is the eye 👁 at the left of the header, which also opens a
  preview (0022).
- The values are those the Outputs show: the root, or the scope chosen in the inputs
  (`live_view::panel_context`), so the graph and the Outputs agree. What a node keeps
  is judged as the ⚡/🗄 icons of the Outputs (`live_view::keeping`): nothing while debug
  display is on, 🗄 crossed out with the reason where persistence is off.
- "There" means `Done` in that context; its `Origin` says from where. For lazy nodes
  nobody shows, the engine peeks into its memory cache without touching the order of
  eviction, and the snapshot carries the set of such nodes (`Snapshot::cached`,
  `ContextSnapshot::cached`) rather than a field of `NodeState::Idle`, so every reader
  of states stays as it was.

## Alternatives
- Looking up the database for idle `persist` nodes too: a query to SQLite for each of
  them after every change.

## Consequences
- An idle `persist` node whose result is stored shows no result until it is shown.
- Browser followers add nothing: the web UI draws the marks from the server's snapshots.
