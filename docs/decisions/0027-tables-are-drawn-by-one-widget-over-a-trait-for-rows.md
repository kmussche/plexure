# 0027 Tables are drawn by one widget over a trait for rows

- Status: accepted
- Date: 2026-12-09
- Commit: feat: the Statistics tab is drawn by the table widget of the data frames

## Context
The Statistics tab had a grid of its own: no hiding of columns, no widths to drag, a
last column which took the free space and right-aligned its value, durations written
by a function of the Runs view. Data frame tabs had all of that in `table_view.rs`,
tied to the pages the worker answers.

## Decision
- `plexure-ui/src/table_widget.rs` draws a table (header with sort arrows, widths of
  decision 0015, rows in view, scroll bar by row number, the menus of columns, floats
  and times) from anything implementing `Rows`: columns (`plexure_core::table::Column`,
  so dtypes decide float and time formats), length, a `Cell` per row and column, the
  order the rows are in, and a `RowState` per row (selected, fill, weak, clickable,
  hover text, accessible label). The widget reports a click on a row and a sort; the
  tab interprets them (a data frame selects a row with `@select`, Statistics its node).
- `TableSettings` (order, hidden columns, widths, row numbers, float and time formats)
  is what the user chose; `TableView` flattens it, so its JSON keeps its shape.
  Statistics keeps one `TableSettings` in the global saved state, as its columns are the
  same for every file. Sorting is by the rows: the worker sorts pages, Statistics sorts
  its own rows.
- `Look` is how a table is drawn beyond that: data types in the header, row numbers,
  and widths fitted to the rows in view where the user chose none. Statistics has no row
  numbers and no data types, its times are `Duration(time_unit='us')` columns.

## Alternatives
- Statistics faking a `TableInfo` and `Page` for `table_view`: its rows are selected and
  tinted by node, and data frame code would know about Statistics.

## Consequences
- Runs, Database, Jobs and other grids can move onto the widget one by one.
- Statistics scrolls itself, like data frames, instead of through the dock's scroll
  area; the durations follow the table's format, not `duration_text`.
