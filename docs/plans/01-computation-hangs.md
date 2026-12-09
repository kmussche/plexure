# 01 Nodes sometimes never finish computing

## Goal
Computation always settles. Today, after a reload, a node sometimes stays computing for
good: the Runs tab lists it as running with its duration counting up, and its output
shows a spinner or nothing. Reloading again helps, sometimes only after several tries.
Afterwards a hang cannot happen this way, a run lost on any other path is found and run
again within seconds, and the Runs tab and `plexure show` say enough about a run
underway to diagnose the next problem without a debugger.

What the maintainer saw (web UI, no browser nodes or Pyodide):
- It happened only after a reload (button or file change), and always with inputs
  bound by `override(...)` and tabs with fixed values (contexts below the root), where
  at least a handful of nodes had to run again.
- Nodes of every kind hung: cancellable ones, but also plain ones evaluating a numpy
  expression.
- Only a reload was tried to get going again.

## Decisions
- **Find and fix the cause first**, with a script which reproduces it and a regression
  test at the lowest level which shows it. The safety net below is not a substitute.
- **A diagnostic which stays** (maintainer's decision): each run underway says which
  worker it was sent to, in which context (root, a tab's, a scope's, a hidden one of an
  override, a job's) and when it was sent, in the Runs tab and in `plexure show`.
  Turned down: logging only while debugging (the next hang would need it again).
- **Safety net: reschedule on replacement plus reconciliation, no timeout**
  (maintainer's decision, after the trade-offs were weighed):
  - When a worker replaces another, every run the engine counts as underway that was
    not sent to the new worker is ended (`Outcome::Interrupted`) and its node scheduled
    again. This is a structural guarantee without timers.
  - While runs are underway, the session asks the worker every few seconds which runs it
    has. A run the engine counts as underway and the worker does not know is lost: it
    is ended with a warning (log and Runs tab) and scheduled again. This catches a lost
    request or event on any path.
  - Turned down: a watchdog on time. No timeout suits every node (some run for hours),
    telling slow from stuck needs a heartbeat, and a Python thread blocked in C code
    still looks alive. A worker which is alive but deadlocked is shown by the
    diagnostic, not handled automatically.

## Suspects (to be confirmed or ruled out by the reproduction)
Read in `plexure-cli/src/session.rs` (`wind_down`, `loaded`, `retired`, `event`),
`plexure-core/src/contexts.rs` (`ClientContexts::set_graph`) and
`plexure-core/src/engine.rs` (`set_graph_with`, `interrupt`, `overriding`):
- **The grace period of `wind_down`**: while it waits (up to `RELOAD_GRACE`) for
  cancelled runs, the lock is released and the old worker is still `shown.worker`.
  Its `Done`/`Failed` events go to the engine, which may schedule new runs, and
  `publish` sends them to the old worker. `set_graph` then interrupts them, but a request
  queued meanwhile may be sent afterwards, to the new worker or to none.
- **Order within a reload**: `ClientContexts::set_graph` calls `Engine::set_graph`,
  which schedules the root (and, through `overriding`, hidden contexts of overrides)
  before the contexts below the root are set again one by one. Each `set_context`
  schedules again, and hidden contexts below them are made anew. Check that nothing
  started in between is left `Running` in an instance no context resolves to any more
  (`let_go`, `instances.rs`), with no request sent or its answer dropped.
- **Requests queued in the engine across the swap**: `loaded` sets `shown.worker` after
  `set_graph`. Check that requests made then are sent to the new worker and none to
  the old one, and that `Request::Cancel`/`Forget` for runs of the old worker never
  reach the new one.
- **Events of the replaced worker**: dropped by the `_ => return` arm of `event`. Check
  that a run id of the old worker can never be counted as underway in the engine after
  the swap (run ids of one engine continue across workers).
- **Shared instances**: contexts agreeing on a node's values share its run. Check that
  a run shared by a tab's context and a hidden context of an override survives neither
  as `Running` in one and gone in the other, nor ticketless after `let_go`.

## Design
- **Reproduction**: `examples/` gets no new file for this. A test script in
  `tests/` (or the session tests' fixtures) has a few numpy nodes, one cancellable
  node, an input bound with `override(...)`, and contexts below the root as tabs with
  fixed values make them. A session test in `plexure-cli` (real worker) opens it,
  sets the contexts, and reloads while runs are underway, many times with varied timing.
  It asserts that every context settles (no `Running`/`Pending` once the worker is
  idle).
- **A property test of the pure parts**: `Engine` + `Driver` with a scripted worker
  (answers in any order, late answers of a replaced worker, reloads at any point,
  contexts and overrides set and dropped) asserts that the engine settles once the
  scripted worker has answered everything it was sent. Use `proptest` if it is
  already a dependency, else a seeded loop.
- **Runs know their worker**: `Active` (`engine/runs.rs`) gets the generation of the
  worker it was sent to and the time it was sent (`None` until the driver sends it).
  The engine learns of a new worker through one method (`Engine::worker_replaced`,
  called by the session in `loaded`, by `Follower` for browsers). That method ends and
  reschedules what is underway, as decided above, and `Engine::set_graph` no longer
  has to do it on its own.
- **Reconciliation**: a request `Request::Underway { id }` answered by
  `Event::Underway { id, runs }` (`protocol.rs`, `_worker.py`: the runs it has
  received and not yet answered, whether queued or running). The `Driver` sends it when
  runs are underway and none was sent in the last few seconds (`driver.rs`, from the
  `now` it is given, so it stays pure). It sends nothing while idle, and the UI's frame
  rate is untouched. A run sent before the request and missing from the answer is
  ended as lost (`Outcome::Lost`, a new outcome, shown in the Runs tab) and its node
  scheduled again. Pyodide answers the same way (its worker is the same `_worker.py`).
- **Diagnostic**: `Run` (`state.rs`) gets `context` (as the UI names it: root, a tab,
  a scope, an override of a node, a job), `worker` (generation) and `sent` (seconds
  since sent, or not yet). The Runs tab shows them in the details of a run,
  `plexure show` in its list of runs underway, and `RunRecord` keeps `Lost` with them.
  The snapshot's JSON grows, so bump nothing stored, but check `SCHEMA_VERSION` if
  the Runs tab saves columns.

## Steps
1. Reproduction script and session test, failing (or showing the hang with a timeout
   in the test only). Fix the cause or causes found, each with a regression test at the
   lowest level (engine, driver or session). Record which suspects were real.
2. Runs know their worker; `Engine::worker_replaced`; the property test.
3. Reconciliation (`Request::Underway`/`Event::Underway`, `Outcome::Lost`) in the
   driver, worker and Pyodide worker.
4. Diagnostic in `Run`, the Runs tab and `plexure show`.

## Tests
- The session test of step 1 (repeated reloads with overrides and tabs with values).
- Regression tests per cause found.
- The property test over `Engine` + `Driver`.
- Driver tests: a run missing from an `Underway` answer is ended as lost and run again;
  one sent after the request is not; nothing is asked while idle.
- `pytest`: `_worker.py` answers `Underway` with what it has queued and running.
- `egui_kittest`: the Runs tab shows context, worker and the `Lost` outcome.

## Docs
- Spec "Computation" (or "Runs"): that a reload reschedules what was underway, that
  lost runs are found and run again, and what the Runs tab shows of a run.
- Architecture: the worker protocol gets `Underway`, the session's reload sequence.
- A decision record for the cause and the safety net (why no watchdog).
- Guide: a line in the Runs section on what "lost" means.

## Out of scope
A timeout or heartbeat for runs which hang inside the worker; a way to kill a single run
of a worker without replacing it.

## Done
Built as planned, except that the cause of the hang was not found, so the status is
`partial`.

- **Reproduction**: not achieved. A seeded property test (`engine/tests/settling.rs`,
  `Engine` + `Driver` + `ClientContexts` with a scripted worker: answers in any order,
  reloads at any point including abandoned ones, contexts, hidden contexts of overrides,
  jobs, confirmations, lazy nodes, caches, lost requests and answers) and a session test
  with a real worker (`computation_settles_after_reloads_with_overrides_and_contexts` in
  `plexure-cli/tests/cli.rs`, `PLEXURE_SEEDS` for more seeds) settle every time. Suspects
  of the plan ruled out: grace period of `wind_down` (events of the old worker are
  heard, what is queued is interrupted by `worker_replaced`), order of `set_graph` and
  the contexts set again, requests queued across the swap, events of a retired worker,
  shared instances of overrides and tabs.
- **Defects found and fixed** (regression tests): a reload abandoned while winding down
  left the engine in `winding` (`Engine::reload_abandoned`, test
  `an_abandoned_reload_does_not_leave_the_engine_winding_down`); the session built the
  graph after stopping runs, so a load which fails stopped them for nothing (now built
  first); an event line which could not be parsed was dropped silently (now logged); a
  worker thread which ended without an event, or an output with NaN the server cannot
  read, left a run unanswered (now `failed`).
- **Safety net**: `Active::worker`, `Engine::worker_replaced`, `Request::Underway` /
  `Event::Underway`, `Outcome::Lost`, in the driver, `_worker.py` and the Pyodide
  `Follower` (`Driver::queuing`, `sent_now`). The property test fails (`never ends`)
  with the question switched off.
- **Diagnostic**: `Run::context/hidden/worker/sent_secs`, `RunRecord::context/hidden/worker`
  in the Runs tab (hover of the node, the `lost` outcome), `plexure runs` and `status`.
  The context is named per client (`ClientContexts::client_id`); no screenshot was taken
  (a tooltip and a rare state, tested with `egui_kittest`).
- Decision 0026, spec, architecture, guide and AGENTS.md updated.

## Open
The hang the maintainer saw is not explained. If it happens again the Runs tab names the
worker, context and age of the run, and a run the worker does not know is found within
seconds; a worker which is alive but stuck is not handled (out of scope). The property
tests are slow (about 25 s together); shorten them if that matters.
