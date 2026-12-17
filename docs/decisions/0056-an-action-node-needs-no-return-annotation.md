# 0056 A `confirm=True` node needs no return annotation

- Status: accepted
- Date: 2026-12-16
- Commit: feat: confirm nodes need no return annotation

## Context
A node without a return annotation is refused, but an action, such as an upload, returns
nothing.

## Decision
Only a `confirm=True` node may leave the annotation out, which means `None`. It has no
result tab. Recompute and changed inputs ask to be confirmed again. A node bound to it is
given `None`, which orders actions. `persist` is refused with it.

## Alternatives
- Allowing it for every node: a forgotten annotation would pass unnoticed.

## Consequences
Actions are ordered by binding one to another, not by an edge kind of their own.
