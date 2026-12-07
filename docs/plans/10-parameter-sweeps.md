# 10 Parameter sweeps

**Needs plan 09.** A combination is a background context (plan 09).

## Goal

Compute nodes for many parameter values to fill the cache (`cache=True`) and the
database (`persist`), in the background and without changing the values shown. A sweep
is configured in the UI: which nodes, and for each relevant upstream parameter, which
values. The Cartesian product of those values is computed. Low priority: a sweep gives
way to what the user does. A sweep can be automatic: saved with the file and run
whenever the session is idle, so that after a change of code the cache and database
fill again on their own.

## Decisions

- **Targets**: one or more nodes, chosen only among nodes with `persist` or `cache`
  (others are not offered: their results would be dropped). Nodes upstream of them are
  computed as needed whatever they keep.
- **Nodes that need confirming** (`confirm=True`): a sweep never runs one the user did
  not explicitly include. Every `confirm` node a sweep would run (a target, or upstream
  of one, on any branch the combinations can choose) is listed in the editor with its
  own checkbox, whether or not it has `cache`/`persist`. A sweep cannot start or be
  saved while one is not ticked; the editor and `plexure sweep` say which. Including
  one counts as confirming it for every combination of the sweep, so the sweep does not
  stop at `NodeState::Blocked`. A `confirm` node that only becomes reachable after a
  reload makes an automatic sweep stop with a problem shown, until the user includes
  it.
- **Axes**: the parameters offered are the union of the parameter sets of the chosen
  targets (`Graph::parameter_set`, on the graph with all branches, so a condition and
  the parameters of every branch are offered). For each the user picks values, or leaves
  it out; a parameter left out keeps the value set in the inputs (and follows it while
  the sweep runs). The product is over the parameters given values, in the order they
  were added, the last one changing fastest.
- **Running**: at most `parallel` combinations at a time, a number of the sweep set in
  the editor (default 1, at least 1), each as a temporary child context of the
  root (plan 09) with the combination's values, `priority: Background`, the included
  `confirm` nodes as `confirmed`, and the targets demanded; dropped when all targets
  settled. Combinations already stored or cached resolve to finished instances and cost
  nothing; a combination equal to the root's values shares the root's instances.
- **Low priority** (maintainer's decision): a sweep starts only when the session is
  idle. When other work comes (a foreground instance ready or running), it stops
  starting new combinations, and new background instances within them, until idle again;
  runs already started finish and are not cancelled. The engine does this (plan 09: no
  background instance starts while a foreground one is ready or running); the session
  starts no new combination while the engine has foreground work.
- **Automatic**: a sweep is either run once (started from the panel, gone when done) or
  saved and automatic. Automatic sweeps are kept per file in the UI's saved state and
  sent to the session when the file is shown. The session runs them at background
  priority, so in effect whenever it is idle; again after a reload (the graph may have changed: axes and targets are matched
  by name; what no longer exists is dropped with a warning in the panel) and after a
  restart. A finished automatic sweep is idle until something invalidates part of it
  (a reload, Recompute, Clear); then it goes over the combinations again, which only
  computes what is missing.
- Sweeps are per file. A sweep of a parked file (not shown) does not run (v1).

## Design

- `crates/plexure-core/src/sweep.rs` (pure):
  - values of an axis: `enum Values { List(Vec<String>), Range { start, stop, step }
    /* numbers, stop included if hit */, AllChoices /* bool, enum, Literal */, Recent
    /* keep_recent */ }`, expanded with the parameter's `Limits` (values the limits
    refuse are reported before starting);
  - `Sweep { id, name, targets: Vec<String>, confirmed: Vec<String>, axes:
    Vec<(SavedKey, Values)>, automatic: bool, parallel: u32 }`: nodes by name and parameters by
    identity, so that it can be saved and survives reloads;
  - `Sweep::needs_confirming(&Graph) -> Vec<NodeId>`: the `confirm` targets and the
    `confirm` nodes upstream of the targets on `Graph::all_branches`;
  - `Sweep::resolve(&Graph) -> Result<ResolvedSweep, Vec<String>>`,
    `ResolvedSweep::combinations()` (an iterator) and `count()`. A sweep over more than
    1000 combinations needs confirming (UI) / `--yes` (CLI).
- Session (`session.rs`): `sweeps: Vec<SweepState { sweep, next: usize, done, failed:
  Vec<(combination, Failure)>, paused, underway }>`; on every engine update: if a sweep
  is not paused, the engine has no foreground work, and fewer than `parallel`
  combinations are underway, set the context of the next combination
  (`SetContext`, with an id from a range the UI does not use); when the targets as that
  context resolves them are `Done`/`Failed`/`Cancelled`, record that, `DropContext`
  and go on. After a reload or an invalidation of a target, automatic sweeps start
  over at 0.
- Frontend (`frontend.rs`): `UiAction::SetSweeps(Vec<Sweep>)` (the saved automatic
  ones, sent after `Restore`), `StartSweep(Sweep)`, `PauseSweep { id }`, `ResumeSweep`,
  `CancelSweep`; `Snapshot::sweeps: Vec<SweepStatus { id, total, done, failed, paused,
  current: Option<combination>, problems: Vec<String> }>`.
- UI: a "Sweeps" panel (`crates/plexure-ui/src/sweeps_view.rs`, like `runs_view.rs`):
  - list of sweeps of the file with progress (done/total, failures), pause/resume,
    cancel, edit, delete;
  - editor: targets (checkboxes of the `persist`/`cache` nodes), then the parameters
    their sets offer, each with "keep current value" or values: a list text, range
    fields for numbers, "all choices" for bool/enum/`Literal`; the number of
    combinations; "At once" (`parallel`, default 1); "Automatic" checkbox; Start /
    Save;
  - the node's "…" menu in Outputs gets "Sweep…" (only for `persist`/`cache` nodes),
    opening the editor with the node chosen.
  - Saved state (`persist.rs`, `saved.rs`): automatic sweeps per file; bump
    `SCHEMA_VERSION`.
- CLI: `plexure sweep NODE[,NODE] p=1,2,3 q=0:1:0.25 r=*` (`*` = all choices) runs
  once (`command.rs` / `control.rs`); `plexure sweep` lists sweeps of the session,
  `plexure sweep --cancel ID`. Automatic sweeps are made in the UI only (v1).
- Runs tab: runs of sweeps are marked with the sweep and the combination.

## Tests

- `sweep.rs`: product order, ranges with float steps (no drift: compute `start + i *
  step`), limits refusing values, `AllChoices` for bool/enum, `resolve` dropping a
  target or axis that is gone.
- Session: a sweep over 3×2 values of a `persist` node stores 6 rows; with
  `parallel: 2` two combinations run at once, never more; changing a parameter in the
  root while the sweep runs computes the root first, the combination already running
  finishes and no new one starts until the root is done; an automatic
  sweep starts over after a reload and computes only what is missing.
- `sweep.rs`: `needs_confirming` finds a `confirm` node upstream on a branch not in
  use; a sweep missing one in `confirmed` is refused.
- Session: an included `confirm` node runs for every combination without blocking.
- kittest: the editor offers only `persist`/`cache` nodes and the parameters of the
  chosen ones, plus a checkbox per `confirm` node they need, and Start is disabled until
  those are ticked; shows the count for a list and a range; Save sends `SetSweeps`.

## Docs

- Guide: a section "Sweeps"; spec: sweeps; example: a sweep-friendly `persist` node in
  an example (e.g. `examples/` file with persistence), mentioned in its docstring.

## Out of scope

- Priorities between sweeps; sweeping over the values
  of a node-defined parameter which change with its node.
