# 0018 Statistics of compute times are counted by the UI from run records

- Status: accepted
- Date: 2026-12-08
- Commit: feat: Statistics tab with the compute times of the runs per node

## Context
Users wanted, per node, how many runs ended how and what they took (last, mean, median,
min, max, total), in a tab of its own.

## Decision
- The UI counts the run records the Runs tab gets (maintainer's decision): no change to
  the session or the protocol. `statistics_view::Statistics::count` sees each update
  before `Records::receive` and counts by source and entry number (`seen` per source),
  so records told again after a reconnection or on showing a file again count nothing.
  It goes on counting when the Runs tab drops or clears records; "Reset" starts over.
- Times are of runs that ended `Done` or `Discarded` (both computed a whole result);
  failed and cancelled runs are counted, not timed. Runs of jobs and browser nodes count.
- Per file, by node name, not saved; names gone from the graph stay greyed.
- Only in this tab (maintainer's decision): no column in the Outputs, nothing in the
  graph.

## Alternatives
- Statistics kept by the session: they would count while no UI is connected and be
  shared by browsers, but need a new message.

## Consequences
- Each UI has its own statistics since it started; none per parameter values, none
  across restarts.
