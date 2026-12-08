# 04 Statistics of compute times per node

## Goal

A "Statistics" tab (in the View menu next to "Runs", opened on its own) lists, per node
of the file shown, what the runs which ended took: how many ran to the end, failed,
were cancelled or discarded, and the last, mean, median, minimum, maximum and total
time of those that finished. Clicking a column header sorts by it. Clicking a row
selects the node, as in the Outputs and the graph. Selecting a node there highlights
its row here and scrolls to it, with the same tints for what is upstream and
downstream.

| Node     | Done | Failed | Cancelled | Last  | Mean  | Median | Min   | Max   | Total |
|----------|------|--------|-----------|-------|-------|--------|-------|-------|-------|
| spectrum | 12   | 0      | 1         | 1.2 s | 1.4 s | 1.3 s  | 1.1 s | 2.5 s | 17 s  |

## Decisions

- **From the run records the Runs tab gets** (maintainer's decision): no change to
  the session or the protocol. The UI adds every record it receives for the first
  time into statistics of its own, which go on counting when the Runs tab drops old
  records (`MAX_RUN_ENTRIES`) and when it is cleared. A "Reset" button in the tab
  starts over. Turned down: statistics kept by the session. They would also count
  while no UI is connected and be shared by browsers, but need a new message, and the
  maintainer asked for what the Runs tab has.
- **What is counted**: times only of runs that ended `Done` (a failed or cancelled
  run is no compute time of a result). `Discarded` runs counted the full time of a
  result, so they are counted with `Done` as times and apart as a number. Columns:
  Done, Failed, Cancelled, Discarded (hidden when all zero), Last, Mean, Median, Min,
  Max, Total. Runs of sweeps and of browser nodes count too: they are runs of the
  node.
- **Per file, by node name**, like the run records (the graph may have changed). Rows
  of names that are no longer in the graph stay, greyed, and cannot be selected. Not
  saved: they are what this UI collected since it started.
- **Only in this tab** (maintainer's decision): no column in the Outputs, no tooltip in
  the graph.

## Design

- `crates/plexure-core/src/history.rs` (pure): `RunStatistics` with `add(&RunRecord)`
  and `nodes() -> impl Iterator<Item = NodeStatistics>`. `NodeStatistics { node,
  done, failed, cancelled, discarded, interrupted, last, mean, median, min, max,
  total }` keeps the times of a node in a `Vec<f64>` for the median (8 bytes a run).
- `crates/plexure-ui/src/records.rs`: `Records::receive` returns the records it took
  as new (a server entry with `seq > latest`, browser records). Replaying a buffer
  after a reconnection, or when the file shown changes back, does not count twice.
  Check what `Update::Browser { replaces: true }` sends again, and count only what is
  beyond what was counted from the browser before.
- `crates/plexure-ui/src/lib.rs`: `PlexureApp::statistics: HashMap<file, RunStatistics>`
  (the key the run records are per file by: `snapshot.graph_file`), fed where
  `poll_runs` updates are received.
- `crates/plexure-ui/src/statistics_view.rs` (new, like `runs_view.rs`):
  `Tab::Statistics` in `dock.rs` (`PANELS`, `title`, default place: with Runs and
  Logging below the graph, but not open by default). A grid with sortable headers
  (sort kept in the app, not saved). Each row's name is a selectable button like
  `live_view`'s name cell (`toggle_selection(Selection::Node(id))`), with the tint of
  `highlight.nodes` for its relation. When `app.selection` changes to a node, scroll
  its row into view (`scroll_to_me`), once per change. Times are formatted with
  `runs_view::duration_text` (make it `pub(crate)`).
- `icons::STATISTICS` (a new icon, e.g. "📊").

## Tests

- `history.rs`: `RunStatistics` from records with each outcome: counts, last, mean,
  median (odd and even counts), min, max, total. Only `Done` and `Discarded` give
  times.
- `records.rs`: a batch received again after a reconnection, and the same file's
  buffer after switching files and back, add nothing to the statistics.
- kittest: with run updates from the `Mock`, the tab lists one row per node with the
  right numbers. Sorting by Mean orders rows. Clicking a row sets the selection (the
  graph highlights the node), and selecting in the Outputs selects the row. A node
  gone from the graph is greyed and cannot be clicked. Reset empties the tab.

## Docs

- Spec: the Statistics tab, next to Runs.
- Guide: one paragraph where the Runs tab is described.
- No example: nothing changes in Python.

## Later

- Statistics per instance (parameter values), and kept across restarts.

## Done

Differences from the plan:

- The statistics are fed by `statistics_view::Statistics::count`, called with each
  update just before `Records::receive`, instead of `Records::receive` returning what
  was new: counting is by the source and number of each entry (`seen` per source), so a
  buffer told again after a reconnection or after showing the file again counts
  nothing, which `Records`, which starts over when its source changes, cannot tell. The
  records of the browser's worker, which replace what it told before, are counted beyond
  how many were counted of that file.
- The file is counted after the snapshot of the frame is applied, keyed by `file_key`.
- The sort arrows are `⬆`/`⬇`, the only arrows in egui's fonts. "Reset" shows only
  where there is something to reset; the tab says "no runs yet" otherwise.
- The interrupted count is kept in `NodeStatistics` but has no column.
- Not added to the guide or spec beyond one paragraph each; no example (no Python change).
