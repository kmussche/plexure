# 13 A journal of notes on results

**Needs plan 10.**

## Goal
"Add note" on a result: a note in Markdown. A "Journal" window lists the notes of the
file by the time they were made. Clicking one opens its node with the parameter values it
was written with.

## Decisions
- Maintainer's decision: notes are Markdown, made on any result, listed in a Journal
  window by creation time, and link back to the node and its values, through a scope
  Plexure makes (plan 10).
- A note keeps the node's name and the values of all parameters upstream of it. It can be
  edited and deleted. Newest first.
- A note whose node or parameters are gone stays, and says what it cannot restore.
- Maintainer's decision: no picture of the result, only the note and the parameters.
- Maintainer's decision: notes are kept in the results database.

## Out of scope
Pictures of results and export to Markdown: to be worked out later.

## Design
Core (the note and what it restores), a table of the results database (`results_db.rs`), `UiAction`, `Tab::Journal`,
rendering as the documentation tab does.

## Tests
Session tests (kept across restarts, restored after a change of the code); UI tests.

## Docs
Spec (new section), guide.

## Done
As planned, with these details:
- "Add note" is the 📝 button in the bar of a result tab and "Add note…" in the menu of a
  node which has a result (the outputs' rows).
- A note keeps the values of the parameters upstream of its node whichever branches are
  chosen, as "Pin values" does, by label and type, as the UI showing the result has them
  when the window opens.
- The notes are asked for with `UiQuery::Journal`, which also changes them, so that a
  failed write is reported; they are not in snapshots. Another UI sees a change when its
  Journal is shown again or with 🔄.
- A node without a tab of its own has the made scope selected instead. A made scope is
  therefore kept while a UI has it selected, also after its last tab is closed.
- No example in `examples/`: a note is made in the UI, not by code. The stored layout only
  gained a tab, and `SCHEMA_VERSION` was already raised since the last release.
