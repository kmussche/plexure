# 15 The Logging tab follows the selected node and scope

**Needs plan 07** (the primary of the selection), **plan 08** (the selected scope of the
UI) **and plan 09** (Control).

## Goal
With a node selected, the Logging tab shows only the records of that node, if asked
also those of the nodes upstream of it, and if asked only those of the runs the selected
scope shows. With nothing (or no node) selected it shows all, as now.

Example: the user clicks `solve` in the graph; Logging shows `node: solve ×` in its bar
and only solve's records. They tick "upstream" and see what `load` and `clean` logged
too, then "this scope" to keep only the runs whose results `tuning` shows.

## Findings
- Records (`plexure-core/src/logs.rs`, `LogRecord`) have time, level, logger, message
  and `node: Option<String>`: the worker sets `_logging.node.name` while it computes a
  node (`_worker.py`) and `_logging.py` sends it with each record. There is no run id.
- `log_view.rs` filters by level and by logger (`LogFilter`, kept with the app).
- Node states in a context carry the run they show (`NodeState::Running|Done { run }`,
  also `Blocked`), in `ContextSnapshot::nodes` (after plan 08, scopes are contexts with
  snapshots like that).
  Runs of browsers have ids from `FIRST_BROWSER_RUN` and log through the same capture.
- `Graph::upstream_nodes` gives what a node depends on.

## Decisions
(Settled by convention, as the maintainer asked for intuitive defaults.)
- **The node filter follows the primary of the graph selection** (plan 07), the one
  the other views follow. A parameter or table selected filters nothing. The bar shows
  it as a chip `node: solve ×`; × turns following off until it is turned on again from
  the same place ("Follow selection" toggle), so that someone who wants everything is
  not filtered by every click. On at first.
- **"Upstream"**: also the records of the nodes `solve` depends on (data dependencies,
  `Graph::upstream_nodes`).
- **"This scope"**: only records of the runs the selected scope shows now for those
  nodes (the run ids of their states in its context), so that records of runs shared
  between scopes count for each. Without it, records of every run of those
  nodes.
- The three settings are saved globally with the other log filters. Records outside any
  node (import, the worker itself) are shown only when no node filter applies.

## Design
- `_logging.py`/`_worker.py`: a thread-local `run` next to `node`, set and cleared with
  it; records gain `"run": run_id`.
- `logs.rs`: `LogRecord::run: Option<RunId>` (`#[serde(default)]`).
- `log_view.rs`: `LogFilter` gains `follow: bool`, `upstream: bool`, `in_scope: bool`;
  `shows` takes the names of the nodes (selection, plus upstream) and the set of run ids
  of the scope (from the node states of the selected scope's context), worked out once per
  frame, not per record. The bar: the chip, two checkboxes, the toggle.
- Saving: the filter is in the global state already (check `persist.rs`); its shape
  changes, so `SCHEMA_VERSION` is bumped (once for the set is enough if another plan
  bumps it too).

## Tests
- Python (`tests/lib`): a record logged in a node's run carries node and run; one logged
  outside has neither.
- `log_view.rs` unit tests: node, upstream, scope filters, and none without a node.
- `egui_kittest`: selecting a node in the graph filters; × shows all; the settings
  survive a restart.

## Docs
Spec (Logging panel), guide where logging is described.

## Done
As planned, with these details:
- The run is a thread-local `_logging.node.run` next to `name`, set and cleared at the same
  three places (`call`, `load_object`, interactive plot callbacks); `LogRecord::run`.
- `LogFilter` has `follow` (on at first), `upstream`, `in_scope`; the app works out a
  `Narrowed` (node names, run ids of the selected scope's states) once per frame
  (`PlexureApp::narrowed_log`). The two checkboxes are grayed while no node is followed.
- Records without a run (those of the session, browsers) are kept by "this scope"; a run
  which failed has no run id in its state, so its records go while "this scope" is on.
- `SCHEMA_VERSION` is 48. Example `examples/logging_nodes.py`.

## Follow-up: the controls in a popup
From the maintainer's testing (2026-12-11): in a narrow tab not all controls of the
bar are to be seen.

Decisions:
- The bar has only "🗑 Clear", a gear button and a **sentence saying what is shown**
  (maintainer's), as "All levels from solve and upstream, this scope".
- The gear opens a popup with all that chooses records: the levels, the logger filter,
  "Follow selection", "upstream" and "this scope". It stays open while they are used and
  closes on a click outside it.
- The chip `node: solve ×` goes: the sentence names the node, and "Follow selection" in
  the popup turns following off.
- The sentence is cut off in a narrow tab, with all of it on hover.

Tests: the popup's controls filter as before; the sentence for each choice. Docs: spec
and guide where the Logging controls are described.
