# 0028 A capped queue of runs, ordered by what is in front

- Status: accepted
- Date: 2026-12-10
- Commit: feat: at most a few runs at once, what is in front of the user first

## Context
Every node whose inputs were ready was started at once, each in a thread of the worker.
A heavy graph (dozens of independent nodes, a job, a sweep of a parameter) slowed every
run down and made what the user looks at wait as long as everything else. The engine is
a pure state machine and everything that ends a run already calls `schedule`, which the
property tests of decision 0026 keep honest: whatever is added must keep everything
settling.

## Decision
- The engine counts the unfinished runs of functions (stale and cancelled ones until they
  end; not loads of stored results, not queries) and starts no more than `max_runs`. The
  session says 2, `--max-runs N` fixes it for the session, else the UI chooses it in the
  session settings and it is saved with the UI's state. The browser follower's engine has
  one place (Pyodide has no threads), a bare `Engine` none (its tests do not mean to
  queue).
- `next_state` no longer starts a ready run: it marks it `Pending` and hands it to a
  `Queue` (`engine/queue.rs`); `dispatch`, at the end of `schedule`, starts as many as
  there are places. A pending instance is not settled, so every pass finds it again, and
  whatever frees a place (done, failed, cancelled, lost, abandoned, a new worker) already
  schedules. Raising the cap schedules; lowering it stops nothing.
- Ordering only matters when there are too few places, and then it is by (level, depth,
  the pass in which it became ready, node, context). The level is: needed by a tab in
  front, in view otherwise, the rest, background (jobs). The depth is the longest path
  from a source, so upstream comes before downstream; the pass number is the age.
  "In front" is the active tab of its dock node (`Docking::visible`), which the UI tells
  with `UiAction::Demand::visible` next to `nodes`; the session unions it over clients.
  Contexts which agree on an instance share the best of their ranks.
- A run underway is never stopped for another; background contexts start nothing while a
  foreground one has a run underway, which `dispatch` checks too.
- A confirmed call which waits for a place stays confirmed (`Queue::confirmed`).

## Alternatives
- A semaphore in the worker: the engine would not know what waits, so neither the UI
  nor `plexure runs` could say so, nothing could be reordered, and cancelling or
  replacing a waiting run would need a protocol of its own.
- Plain topological order as the rank: the order is a stack pop, so independent nodes
  come out in the reverse of their definition, which says nothing the user can predict.
- Stopping low-priority runs when something visible is ready: wasted work, and most
  nodes cannot be cancelled.
- Visibility by the UI as the only criterion (no levels): a node in view in the outputs
  list would be no better than a node nobody asked for.

## Consequences
- A graph of slow independent nodes is no longer all underway at once; users with many
  cores raise the number.
- Tests which count runs started at once must say `set_max_runs`.
- The UI sends what is in front even for graphs without lazy nodes.
- Changing what is in front only reorders what waits.
