# 01 Settings are kept across updates

## Goal
What was chosen in the settings ("When the file changes" among them) is still chosen
after Plexure is updated.

## Findings
Reported: the reload mode often has to be chosen again, perhaps only after updates. It
is global and kept across restarts on the same port (8080 by default; covered by
`test_everything_is_as_it_was_after_a_restart`). Another `SCHEMA_VERSION` discards
everything the UI stored, the settings with it, and the version changes with most
releases (48 in 0.4.0, 50 in 0.5.0). The dark theme follows the system while not chosen,
so it can seem kept. Likely the cause, not proven.

## Decisions
- Maintainer's decision: the reload mode is a global setting.
- Settings (reload mode, theme, runs at once, browser workers, tooltip and the like)
  survive another schema version. Layouts, tabs and places are still discarded.

## Design
An entry of its own for settings, which `state_db.rs` and `db.js` keep when they discard
the rest. Read field by field: an unknown or unreadable one is its default.

## Tests
State database and e2e tests: another version keeps the settings and nothing else.

## Docs
Spec "Keeping state", AGENTS.md on `SCHEMA_VERSION`.

## Done
As planned, with these details:
- The entry is `settings` (`Settings` in `persist.rs`), and `SCHEMA_VERSION` is 51. What was
  chosen before this update is still lost once: it is in the old `global` entry.
- Settings are the choices: also the lock of the graph, "Highlight related", hiding the
  parameter nodes, the items of the output rows, hiding the column types and the filters of
  the Logging view. The open sections of Control, the view of Statistics and the folders
  picked from before are discarded like layouts.
- A damaged database is still started over, settings included.
