# 0026 Lost runs are found by asking the worker, not by a timeout

- Status: accepted
- Date: 2026-12-09
- Commit: fix: runs which a worker never answers are found and computed again, and say where they are

## Context
After a reload, with inputs bound by `override(...)` and tabs with values of their own, a
node sometimes stayed "running" for good (plain ones too); reloading again helped. The run
was counted underway by the engine and nobody was going to answer it. The cause was not
reproduced: a seeded property test of `Engine` + `Driver` with a scripted worker (answers
in any order, reloads at any point, contexts, hidden override contexts, jobs, confirmations,
lost requests and answers) and a session test with a real worker (many reloads while
contexts and overrides compute) both settle. Ruled out by them: the order of `set_graph`
and the contexts set again, shared instances of overrides and tabs, requests queued across
the swap, events of a retired worker. What the work did find, and fix:
- a reload whose load was abandoned during the grace period (another file shown, a newer
  load) left the engine winding down, so that nothing it held back was scheduled again;
- an event the session could not parse was dropped without a trace, which is an answer
  which never comes; likewise a worker thread which ended without an event.

## Decision
- **Runs know their worker** (`Active::worker`) and `Engine::worker_replaced` ends and
  reschedules what the old one had, once, whoever replaces a worker (session, `Follower`).
- **Reconciliation, not a timer**: while runs are underway the `Driver` asks the worker
  every `UNDERWAY_EVERY` seconds which runs it has (`Request::Underway`). The worker
  answers from the runs received and not yet ended by an event written. A run sent before
  the question and missing from the answer is `Outcome::Lost`, logged as a warning and
  scheduled again. Nothing is asked while idle.
- **The diagnostic stays**: a run underway says its worker, the time since it was sent and
  its context (`Run::context/hidden/worker/sent_secs`, `RunRecord`), in the Runs tab and
  in `plexure runs|status`.
- The worker refuses to write a line the server cannot read and reports what goes wrong
  around a call, and the session logs lines it cannot read.

## Alternatives
- A watchdog on run time: no timeout suits every node (some take hours), telling slow from
  stuck needs a heartbeat, and a thread blocked in C code still looks alive.
- Only rescheduling on replacement: leaves a lost request or event on any other path.

## Consequences
- A worker which is alive but deadlocked is not handled: its runs stay known to it. The
  diagnostic shows them.
- The original hang may have another cause; if it happens again, the Runs tab shows the
  run as lost within seconds, or, if it does not, says which worker and context hold it.
