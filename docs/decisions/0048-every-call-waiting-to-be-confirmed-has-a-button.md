# 0048 Every call waiting to be confirmed is offered, those of overrides too

- Status: accepted
- Date: 2026-12-14
- Commit: fix: a confirmation asked for by an override has a button

## Context
An override computes its source in a hidden context. A `confirm` node which uses an
overridden parameter then has two calls, the user's and the override's, and no frontend
showed the second: the node taking the input waited, with no button anywhere.

## Decision
- Calls with different values are confirmed apart: confirming the user's does not confirm
  the override's.
- The snapshot carries every waiting call (`Snapshot::confirmations`), of every context,
  hidden ones included. The Runs tab and the rows are made from it.
- The button is offered where the waiting shows: on the row of the node taking the input,
  on the row of the node to be confirmed (beside its value, so that "Show result" stays)
  and in the Runs tab. `plexure confirm NODE` confirms such a call too, the node's own
  first if that waits.

## Alternatives
- One confirmation for both calls: it would run a call with values the user was not asked
  about.

## Consequences
What offers a confirmation reads the waiting calls, not the state a row happens to show:
a context no frontend shows can ask for one.
