# 07 A documentation tab with contents and search

## Goal
The "Documentation" tab has a table of contents which stays in view, and a search field
which Ctrl-F focuses, also in the web UI. The guide goes from the general idea, to
parameters and nodes, to data types, to advanced features.

## Decisions
- One `guide.md` stays the source (also for the wheel, `plexure docs` and the skill).
- Order: Idea; Running; Nodes and parameters; Data types and views; Keeping results and
  jobs; Advanced; Command line.

## Design
- `docs_view.rs`: split at headings; a side panel with the tree; search lists the
  matching sections with a line of each, Enter and Shift-Enter step through them.
  Marking the matches in the text depends on what `egui_commonmark` allows: check.
- Ctrl-F and Cmd-F are taken while the tab is in front (also the browser's own).
- Reorder and edit `guide.md`.

## Tests
UI tests of contents and search; `test_guide.py` still runs the examples.

## Docs
The guide itself, spec "Help, documentation and licenses".
