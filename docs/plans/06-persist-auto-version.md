# 06 persist with version="auto"

**Needs plans 03, 04.**

## Goal
`@node(persist=True, version="auto")` keeps results in the database for as long as the
code (and everything upstream) is the same, without bumping a version by hand.

## Decisions (the maintainer's)
- Only when asked for: a version stays required for `persist`, "auto" is one of them.
  A refactor or a library upgrade discards results which may have taken hours, and what
  detection misses stays in the database.
- One table for all code versions, with the version as a column, not a table per
  version: every edit would make a table and a folder otherwise.
- Rows of other versions can be removed (the Database panel and `plexure database`).

## Design
`database.rs`, `results_db.rs` (`FORMAT` if the layout changes), inventory, UI.

## Tests
`database.rs` unit tests, session tests with a changed script.

## Docs
Guide, specification, decision record, `examples/persistence.py`.

## Done
- A change of the parameters upstream makes another table (named after a digest of its
  columns) instead of altering one. Its fingerprint is not checked: the version of a row
  says what it was made by.
- The database format did not change.
- `confirm=True` does not keep such a node from being stored: what is expensive is what
  one asks to confirm.
