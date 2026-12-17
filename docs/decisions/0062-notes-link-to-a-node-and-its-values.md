# 0062 A journal note keeps a node and its parameter values, not a picture

- Status: accepted
- Date: 2026-12-17
- Commit: feat: a journal of notes on results

## Context
Findings are to be written down beside the results which showed them, and returned to.

## Decision
A note is Markdown, with the node's name and the values of all parameters upstream of it
(on every branch), kept in the results database and listed newest first in the Journal tab.
Opening one asks for a made scope with those values (0059) and pins the node's tab to it, or
selects it where the node has no tab. A note whose node or parameters are gone stays and
says what it cannot restore. Notes are read and changed with `UiQuery::Journal`, which can
report a failed write; they are not in snapshots.

## Alternatives
- A picture of the result with the note, and export to Markdown: left for later.
- A file of its own for notes: the results database already belongs to the script.

## Consequences
Another UI sees a change when its Journal is shown again or refreshed.
