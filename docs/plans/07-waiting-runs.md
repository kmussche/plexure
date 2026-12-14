# 07 The Runs tab lists the runs which are still to start

## Goal

The Runs tab shows everything which is going to run without the user entering anything:
runs queued for a free place, and nodes waiting for what is upstream of them.

## Today

The tab lists calls waiting to be confirmed (of the main scope only), runs underway and
runs which ended. Runs waiting for a place are only counted (`Snapshot::queued`).

## Decisions

- Queued runs and nodes waiting upstream are listed; nodes missing an input are not.
  (The maintainer: they are supposed to start at some point.)
- Also what waits, further down, for a confirmation: it starts once that is given.
  Not what is downstream of a failure or a cancelled run, nor idle lazy nodes. (Agent's.)
- Of every context (scopes, tabs, jobs, overrides), one row per instance, as runs are.
  (Agent's.)

## Design

- `plexure-core/src/engine` (`queue.rs`, `instances.rs`): read only, the queued runs in
  dispatch order, then the instances which are `Pending` or blocked on an upstream node,
  in topological order, each with what it waits for.
- `state.rs`: these in the snapshot (node, context, job, parameters as far as known).
- `runs_view.rs`: between confirmations and running ones, with status "queued" or
  "waiting for `node`". `plexure runs` lists them too.
- Browser nodes computed by the browser are left out.

## Tests

Engine: a chain gives one queued or running and the others waiting; a missing input
lists nothing; contexts sharing an instance give one row; the queued order is the order
started. `egui_kittest`: the rows, gone once started.

## Docs

Spec (Runs).

## Done

As planned.
