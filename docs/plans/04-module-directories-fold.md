# 04 The directories of "Modules" fold

## Goal
The heading of a directory in the file browser's "Modules" list closes and opens it.

## Decisions
- Open at first; which are closed is kept per root, apart from the folders of "Files".
- Headings stay a flat list, one per directory, not a tree.
- Filtering shows the flat list of matches as before.

## Design
`plexure-ui/src/file_view.rs` (`CollapsingState`), `persist.rs` (`Root`),
`SCHEMA_VERSION`.

## Tests
A UI test: close, restart, still closed.

## Docs
Spec "Choosing files", which now says the headings do not close.

## Done
As planned.
