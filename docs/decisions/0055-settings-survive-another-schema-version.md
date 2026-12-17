# 0055 Settings survive another schema version

- Status: accepted
- Date: 2026-12-16
- Commit: feat: settings are kept across updates

## Context
Another `SCHEMA_VERSION` discards everything the UI stored, and the version changes with
most releases, so choices such as what a changed file does had to be made again.

## Decision
The choices of the user (reload, theme, runs at once, browser workers, tooltip, lock of the
graph, filters and the like) are an entry of their own, `settings` (`Settings` in
`persist.rs`), which `state_db.rs` and `db.js` keep when they discard the rest. It is read
field by field: an unknown or unreadable one is its default.

## Alternatives
- Migrating all stored state between versions: layouts, tabs and places are not worth the
  code.

## Consequences
A setting whose meaning or shape changes gets another name. A new choice of the user goes
there, not in `Global`. A damaged database is still started over, settings included.
