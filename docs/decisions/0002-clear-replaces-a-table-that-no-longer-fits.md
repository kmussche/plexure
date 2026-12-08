# 0002 Clear replaces a `persist` table that no longer fits

- Status: accepted
- Date: 2026-12-07
- Commit: feat: clearing a persist node whose table no longer fits starts a new table

## Context
When the table of a `persist` node no longer fits the graph (other columns, another
fingerprint of what is upstream), the node stores nothing until its `version` changes.
Changing code to get past that is a detour when the old rows are not wanted.

## Decision
Clear on such a node drops the whole table of that version, with the files its rows
name (only paths `database.rs` allows for the table), makes it again for the graph as it
is, and computes the node again so that its current result is stored. The confirmation
says how many rows go; messages name both ways out ("change the version of the node, or
clear its stored results"). A mismatch is told apart from other reasons a table cannot
be used (`Database::mismatched`).

## Alternatives
Migrating rows to the new layout: the old rows were computed by other code, so they are
not results of the new graph.

## Consequences
Only result tables of `persist` nodes. Metadata tables, which hold what users entered,
are never changed or dropped but by `plexure metadata migrate|archive`. Keeping the old
rows is what a new `version` is for. A table whose data storage is missing is not
resettable this way.
