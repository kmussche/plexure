# 0001 What an edge kind means to the user is said by `EdgeKind`

- Status: accepted
- Date: 2026-12-07
- Commit: feat: inspect edges in the graph view

## Context
Hovering an edge in the graph view shows what kind of relation it is. The texts could
live in the UI, or with the kinds in `graph/edges.rs`, where every other meaning of a
kind (`carries_result`, `passes`, `group`, …) is an exhaustive match.

## Decision
`EdgeKind::describe` returns a short name and one sentence per kind, by an exhaustive
match in `graph/edges.rs`. The UI has no texts of its own per kind. Hovering highlights
the edge and its two ends only; there is no `Selection` of an edge for the highlighting
of related boxes. A pinned edge is cleared when the graph changes, as edges have no
identity across graph versions.

## Consequences
A new `EdgeKind` does not compile until it is described. `EdgeKind::ALL` lists the
kinds for tests and anything else iterating over them.
