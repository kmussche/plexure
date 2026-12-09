# 0010 Sweeps are background contexts of the session

- Status: replaced by 0024
- Date: 2026-12-08
- Commit: feat: parameter sweeps, in the background, configured in the UI

## Context
Users wanted the cache and database filled for many parameter values, in the background,
without changing the values shown, and again on their own after the code changed.

## Decision
- Each combination is a `Priority::Background` context below the root (0009) with the
  combination's values, its targets in view and the included `confirm` nodes confirmed,
  dropped once the targets settled. Stored, cached or shared results cost nothing.
- Targets are only `cache`/`persist` nodes: other results would be dropped with the
  context.
- **Never confirm without consent**: every `confirm` node the sweep would run, on any
  branch its combinations can choose, has to be included explicitly; a sweep missing one
  does not start or save, and an automatic one stops with a problem when one appears
  after a reload.
- **Low priority** (maintainer's decision): no new combination, and nothing new within
  one, while a foreground context has work underway; what started finishes.
- Sweeps are the session's, run by pure core code (`Sweeps::advance` in `sweep.rs`),
  not the UI's: they run with the UI closed and are tested without a worker. Automatic
  sweeps are saved by the UI per file and sent with `Restore`; they start over after a
  reload and when Recompute or Clear touches what they compute.
- Axes are kept by parameter identity (label and type) and targets by name, so that a
  sweep survives reloads; what is gone is dropped with a warning.

## Consequences
- Combinations are always below the root, also while the inputs show a scope (0013): a
  sweep varies values around the root's.
- Nodes upstream which keep nothing are computed again for each combination.
- Sweeps of files not shown do not start combinations (v1). More than 1000 combinations
  need confirming.
