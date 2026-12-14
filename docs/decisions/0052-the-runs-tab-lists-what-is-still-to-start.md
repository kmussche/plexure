# 0052 The Runs tab lists what is still to start

- Status: accepted
- Date: 2026-12-14
- Commit: feat: the Runs tab lists the runs which are queued or waiting upstream

## Context
Runs waiting for a free place were only counted, and nodes waiting for what is upstream of
them were not listed at all.

## Decision
- Listed is what will run without the user doing anything: queued calls in the order they
  get a place, then nodes waiting upstream, upstream first, also those which wait, further
  up, for a confirmation.
- Not listed: nodes missing a value, those downstream of a failure or a cancelled run,
  idle lazy nodes and what a browser computes.
- One row per instance, of every context, as runs are. `Engine::upcoming` only reads; the
  snapshot carries it (`Snapshot::upcoming`).

## Alternatives
- Listing every node without a result: what waits for the user is not going to start.

## Consequences
A new way for a node to wait has to say whether it ends by itself.
