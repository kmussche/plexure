# 17 An option to hide the data types in table headers

**Needs plan 03** (the shared table widget and its column menu).

## Goal
One setting hides the data types shown under the column names, in every table: results,
stored results, Statistics and the Database panel. Headers are then one line and columns
narrower.

## Findings
- The header of `table_view.rs` draws the name and, below it, the type small and weak
  (`info.dtype`); the fitted widths (decision 0015, `column_width`, `width_of`) count
  the type's text too.
- Plan 03 turns the drawing into a shared widget with a column menu, used by every table.

## Decisions
(By convention.)
- **Global, saved**, default as now (types shown): "Show column types" in the column
  menu of every table (a checkbox, the same for all), and in the View menu next to the
  other view settings.
- **Hidden**: the header is one line, the type is in the header's hover text, and the
  fitted widths no longer count it.

## Design
`table_view.rs` (the shared widget of plan 03): a `show_types: bool` passed in from the
app; header and `column_width` honour it. `PlexureApp` keeps it in the global saved state
(`persist.rs`; the shape of that entry changes: `SCHEMA_VERSION`, once for the set).

## Tests
`egui_kittest`: with the setting off, no type text in the header and the type in its
hover; widths of a column with a long type get smaller; the setting is the same in a
result table and in Statistics and survives a restart.

## Docs
Spec "Data frames" (the header), and where Statistics and the Database panel describe
their tables.

## Done
As planned, with these differences: the flag is `PlexureApp::hide_column_types`
(`Global::hide_column_types`, defaulted, so `SCHEMA_VERSION` is unchanged: older saved
state reads as "types shown"). Statistics never drew types and has no checkbox; the
Database panel has no table with types. The checkbox is in the "Columns" menu of data frame
tabs (`table_widget::menus` takes it as an option) and the View menu.
