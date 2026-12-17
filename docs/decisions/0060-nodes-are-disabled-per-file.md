# 0060 Nodes are disabled for the whole file, and what takes from them too

- Status: accepted
- Date: 2026-12-17
- Commit: feat: nodes can be disabled, by hand or with @node(disable=True)

## Context
Parts of a graph are to be left uncomputed for a while without changing the code.

## Decision
A node is disabled by hand, per file and not per scope, or with `@node(disable=True)`, which
the UI cannot undo. It is kept by the session in the table `plexure_disabled` of the results
database. It spreads along the edges of the branches in use which carry a value (data,
override, decision, a node defining a parameter), not along order-only edges or history
queries. The nodes are faded and their tabs keep what they showed. Parameters are not
disabled by hand, only by being used by disabled nodes alone. What needs a parameter without
a value is faded likewise until there is one, though the engine's state stays "waiting".

## Alternatives
- Per scope: the maintainer chose per file.
- Refusing to start a job which needs a disabled node: only the values of a combination say
  which branches it takes, so each such combination fails and says why.

## Consequences
`Engine::switched_off` is the one place which says what is off.
