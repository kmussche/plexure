# 0039 The Logging tab follows the selected node, and records carry their run

- Status: accepted
- Date: 2026-12-10
- Commit: feat: the Logging tab follows the selected node, with upstream and this scope

## Context
The log had the records of every node and every scope together. Records named the node
being computed but not the run, so those of one scope could not be told apart.

## Decision
- A record carries the run it was made in (`LogRecord::run`, a thread-local of the worker
  next to the node's name).
- With a node as the primary of the graph selection (0030) only its records show, "upstream"
  adds those of the nodes it depends on, and "this scope" keeps those of the runs whose
  results the scope shown has, so that a run shared by scopes counts for each. Following
  is on at first; a selected parameter or table filters nothing. Records outside any node
  show only while no node filters.
- The bar has Clear, a gear and a sentence saying which records show; what chooses them is
  in the popup of the gear (commit "the Logging controls are in a popup").

## Alternatives
The controls in the bar, with a chip `node: solve ×`: in a narrow tab not all of them
were to be seen.

## Consequences
Records without a run (of the session, of browsers) are kept by "this scope". A failed run
has no run id in its state, so its records are hidden while "this scope" is on.
