# 05 Computation is ordered by what the user is looking at

**Needs plan 01** (the scheduling must be understood and settle first; this changes when
runs are sent, which plan 01's reconciliation and diagnostic must account for).

## Goal
At most a few node functions run at once (2 by default), and when more are ready, those
which contribute to a tab in front come first. A tab in front is a table, image, plot or
value tab that is the active tab of its dock node, also one with fixed values or of a
scope. The user sees what they look at sooner, and a heavy graph no longer starts
dozens of threads which slow each other down.

Example: a file with ten slow nodes, two tabs open, one in front. After a parameter
change the nodes upstream of the tab in front run first, two at a time. Then the
nodes of the tab behind it run, then what is demanded otherwise (Outputs, scopes), then
jobs.

## Findings
Today nothing is queued: the engine sends every ready run at once, and the worker starts
a thread for each request without limit (`_worker.py`, `Worker.spawn`). Only
`Priority::Background` (jobs, `engine/contexts.rs`) holds work back, until
`foreground_busy()` is false. Ordering alone would change nothing.

## Decisions
- **A cap on runs at once, with an ordered queue** (maintainer's decision). Turned down:
  holding back only what is not visible, without a cap (no limit on threads), and
  both together (more than needed).
- **Default 2** (maintainer's decision), set with a command line flag and in the UI's
  settings window (⚙, which becomes "Session settings", next to the Pyodide mode).
  Turned down: the number of cores (a graph of numpy nodes contends anyway, and two
  keeps the UI's own requests answered quickly), unlimited by default.
- **What counts against the cap** (maintainer's decision): runs of node functions
  (`Request::Run`), foreground and background, including stale runs until they end
  (they still use a core) and cancelled ones until they stop. Not loads of stored
  results (`Request::Load`), nor queries (pages, images, frames), which are answered
  at once.
- **"Visible" is a tab in front** (maintainer's decision): the active tab of its dock
  node in a shown window. Not the Outputs rows, graph marks or the scope shown, which
  are demanded but not visible in this sense.
- **Several clients: the union** (maintainer's decision): visible to one client is
  visible, as demand is united per client today.
- **The order**: 1. needed by a tab in front, 2. demanded otherwise (open tabs behind
  others, Outputs, scopes, lazy nodes resumed), 3. background (jobs). Within a level:
  topological order (upstream first, what unblocks most), then the order they became
  ready. Deterministic. (Maintainer's decision for the tie-break.)
- Runs are never interrupted to make room: only the queue is ordered.
- Precedence of the setting: a `--max-runs` given on the command line is the
  session's value, and a UI's saved choice does not replace it. Without the flag, the
  UI's saved choice applies on `Restore`. A change in the UI applies at once to what
  starts next.

## Design
- **Demand says what is visible.** `Demand` (`state.rs`) gets `visible:
  BTreeSet<String>` (node names, a subset of `nodes`) per context, like `nodes`.
  `PlexureApp::sync_contexts` (and the root's demand) fills it from the tabs that are
  the active tab of their dock node (`egui_dock`'s focused/active tab per node; a tab
  in a floating window counts while the window is open). It is sent only when it
  changes. Session: united per client like `nodes` (`ClientContexts`), given to the
  engine with `set_demand_in`.
- **Engine.** `engine/demand.rs` keeps visible per context and works out the level of
  each ready instance: level 1 if it is (upstream of) a node visible in any context
  resolving to it, else 2 if demanded, else 3 (background contexts). `Engine::schedule`
  (or the place that turns ready instances into `Request::Run`) no longer sends all:
  it keeps ready instances in a queue (`engine/runs.rs` or a new `engine/queue.rs`,
  a part with no `Engine` calls, per AGENTS.md), and sends while
  `active runs < max_runs`. The queue is ordered by (level, topological index, time
  ready). When a run ends (done, failed, cancelled, interrupted, lost) or demand
  changes, the queue is looked at again. `NodeState::Pending` stays the state of a
  queued instance. The Runs tab may list queued ones as "queued" (see plan 01's
  diagnostic).
- `Priority::Background` keeps its meaning: background starts nothing while the
  foreground has anything ready or running, so jobs come last.
  `Job::parallel` stays a limit of combinations, under the session's cap.
- `Engine::set_max_runs(n)` (`n >= 1`). `UiAction::SetMaxRuns { n }` (`frontend.rs`,
  `Session::apply`, backends, `Mock`), `Snapshot::max_runs`. Refused to confined web
  clients? No: it is like the Pyodide mode, which they may change; follow what
  `SetPyodide` does.
- **Command line**: `--max-runs N` on `ui`, `web`, `serve` and `start`
  (`plexure-cli`), given to the session at start. `plexure show` prints the cap and
  how many runs are queued.
- **UI**: `reload_settings.rs` becomes the session settings (rename the window and the
  module, `session_settings.rs`). A row "Runs at once" with a number field (1..=64),
  saved in the global state like `pyodide` (`persist.rs`); bump `SCHEMA_VERSION`.
- **Browsers**: the `Follower`'s engine runs one at a time anyway (Pyodide has no
  threads). Its cap is 1, and the order applies the same way.

## Tests
- Engine (pure): with a cap of 2 and five ready nodes, two are sent. The next sent after
  one ends is the visible one before a demanded one, and upstream before downstream within
  a level, then by age. Background waits for the foreground. Stale runs count until
  they end. Visibility in a context below the root counts. Changing visibility re-orders
  the queue, not what runs.
- Engine: changing the cap up starts queued runs at once; down stops nothing.
- Session: demand from two clients is united for `visible`.
- `egui_kittest`: the active tab of each dock node is reported as visible, a tab behind
  another is not; the settings window changes the cap.
- `--max-runs` is passed to the session (a CLI test).

## Docs
- Spec "Computation": the cap, the order, what "visible" is. "User interface": the
  session settings window.
- Guide: a line on `--max-runs` and the setting, for heavy graphs.
- Architecture: the queue in the engine.
- A decision record: cap and order instead of unlimited threads.

## Out of scope
Pausing or interrupting runs that are underway to make room; a cap per node or a
resource model (GPU, memory).

## Done
As planned, with these differences. Decision 0028, spec ("How many at once, and in what
order"), guide, architecture and AGENTS.md describe it.
- The order has four levels (in front, in view, the rest, background), not three, and
  within a level the rank is the depth from a source of the graph, then the pass in
  which the run became ready, then node and context. Raw topological position is not
  used: it is a stack pop, so independent nodes come out in reverse of their definition.
- A bare `Engine` has no cap (its tests do not mean to queue); the session says
  `DEFAULT_MAX_RUNS` = 2, the `Follower`'s engine 1. Because the follower holds its one
  place for a stale run, `Engine::abandon` now schedules, and the `Follower` pump takes
  up the replacing run at once.
- A confirmed call waiting for a place stays confirmed (`Queue::confirmed`), else it
  flipped back to `Blocked`.
- The UI sends `visible` in `UiAction::Demand` even for graphs with no lazy nodes; the
  web client keeps it for reconnecting and gives it to its `Follower`.
- The settings window is "Session settings" (`session_settings.rs`, was
  `reload_settings.rs`); `SCHEMA_VERSION` is 41 (`Global::max_runs`, `Restore::max_runs`).
- Tests: `engine/tests/queue.rs`, the property tests of `settling.rs` run with caps (1, 2
  with a cache, and with loss and cap changes, which also set what is in front), the
  UI tests of what is in front and of the settings row, and session tests in
  `plexure-cli/tests/cli.rs` with real slow nodes (the number underway never exceeds the
  cap, `--max-runs` is fixed, restore, the union of two clients' tabs in front).
- Example `examples/many_runs.py`. Checked by hand with `plexure start examples/many_runs.py`
  and `plexure runs`: two underway and "1 waiting for a place (at most 2 run at once)";
  with `--max-runs 1` one underway. Screenshot of the settings window taken.

## Open
- The tab in front is by dock node only; a tab covered by a floating window is still in
  front. Unknown whether that matters.
- The UI test of the web page's own `Demand` handling is not automated (the Playwright
  tests were not run).
