# 03 The Statistics tab uses the table machinery

## Goal
The Statistics tab is a table like the data frame tabs: columns can be hidden and shown
from the column menu, rows sorted by clicking a header, widths are fitted to the rows in
view and can be dragged, and durations follow the table's time formats. Clicking a node
still selects it in the graph, and the selection and highlight still show in the rows.
It no longer has the bug where the right-most column takes all the free space and
right-aligns its value, which leaves a gap between the last two columns. The view's
settings are kept across restarts.

## Decisions
- **A shared table widget over a trait for rows** (maintainer's decision). The drawing of
  `table_view.rs` (header with sort arrows, column menu, fitted and dragged widths of
  decision 0015, cells, scrolling, float and time formats) becomes a widget which draws
  whatever implements a trait for rows. The worker's pages are one implementation, the
  rows in memory of Statistics another. Each tab keeps its own behaviour on a click:
  a data frame selects a row (`@select`), Statistics selects the node. Turned down:
  having Statistics fake a `TableInfo` + `Page` for `table_view` with a local source.
  The selection and highlight of a node column do not fit it, and it would make the
  data frame code know about Statistics.
- **Statistics only** (maintainer's decision): Runs, Database, Jobs and the other grids
  keep their own drawing and move later, each when there is a reason.
- **What Statistics gets** (maintainer's decision): hiding columns, sorting, fitted and
  dragged widths, the time formats for the durations, and selecting the node. No row
  numbers. The float format menu only if a column is a float (none is now: counts are
  integers, times durations).
- **Settings saved globally** (maintainer's decision): one set for the Statistics tab
  (hidden columns, sort, widths, time formats) in the global saved state, since the
  columns are the same for every file. Bump `SCHEMA_VERSION`. Turned down: per file
  (no reason for them to differ), not saved (as today).

## Design
- `plexure-ui/src/table_view.rs` is split:
  - `table_view/grid.rs` (or `table_widget.rs`): the widget. It holds `TableSettings`
    (sort, hidden, widths, row numbers hidden, float format, time formats, moved out
    of `TableView` so the field layout of what is saved can change; check the JSON
    stays the same shape, else it is covered by the bump). It draws through a trait,
    say `Rows`:
    - `columns(&self) -> &[Column]` (`plexure_core::table::Column`, so dtypes, float
      and time handling stay as they are),
    - `len(&self) -> u64`, `cells(&self, range) -> rows in view` (already formatted by
      the shared formatting of decision 0020, or raw values the widget formats; follow
      what `grid`/`contents` do today),
    - `sortable(&self) -> bool`, and how sorting is applied: the worker sorts what it
      sends (the sort goes into `PageQuery`), rows in memory are sorted by the widget
      or by the implementation,
    - per row: whether it is selected, a highlight colour, and whether it is weak (a node
      gone from the graph),
    - a click on a row, which the widget reports and the tab interprets.
  - `table_view.rs` keeps what is about data frames: queries, pages, `@select`,
    `ShownTable` for the tests, `Fixed`.
- `plexure-ui/src/statistics_view.rs`: `NodeStatistics` rows implement the trait.
  Columns: Node (`str`), Done, Failed, Cancelled, Discarded (`UInt64`), Last, Mean,
  Median, Min, Max, Total (`Duration`, so the time formats apply; today
  `runs_view::duration_text`). Discarded stays hidden by default while it is zero
  everywhere. `Sort`/`Column` of this file go, replaced by the widget's. "Reset" and
  "no runs yet" stay above the table. Scrolling to the selected node
  (`Statistics::scrolled`) stays.
- The last column is not stretched: the widget's columns take their widths, the space
  after them is empty. That is already true of data frames (decision 0015); check that it
  is in the widget, not in the data frame code.
- Saved state: the Statistics `TableSettings` in the global entries of `persist.rs`.

## Tests
- `egui_kittest` in `plexure-ui`:
  - Statistics: hiding a column from the column menu, sorting by a header (both ways),
    and that the last column is no wider than its contents.
  - Clicking a node selects it in the graph, and a selected node is shown selected.
  - The settings survive a save and restore.
- The existing table tests pass unchanged (data frames, arrays, stored results), as proof
  that the split changed nothing there.

## Docs
- Spec "User interface" (Statistics): what the tab can do now.
- Decision 0018 stands (counting by the UI). A new record only if the widget's trait
  is worth one ("tables in the UI are drawn by one widget over a trait for rows").
- Architecture: the table widget in `plexure-ui`, if it names the table view.

## Later
Runs, Database, Jobs and the other hand-drawn grids on the same widget.

## Done
As planned, with these details:
- The widget is `plexure-ui/src/table_widget.rs` (not a subdirectory of `table_view`):
  `Rows`, `Cell`, `RowState`, `TableSettings` (flattened into `TableView`, the JSON
  of data frames is unchanged), `Look` (data types in headers, row numbers, fitted
  default widths: the hook for the later setting that hides the data types, header drawing
  is only in `Table::show`), `allocate` (scrolling by row, shared) and `menus`. A decision
  record (0027) says it.
- Sorting cycles ascending, descending, none for both tables (Statistics started
  with the largest first and only reversed); none is the order of the node names.
- "Discarded" is left out of the columns (so also of the Columns menu) while it is zero
  everywhere, instead of being hidden.
- The widget fits a column without a width of the user's to the rows in view only where
  `Look::fit_unset` (Statistics); data frames keep the width from name and type. "Fit
  columns" and a double click on an edge fit to the rows in view, not to the whole page
  loaded.
- The Statistics tab no longer has the dock's scroll area (the table scrolls itself),
  so tests of it put the tab in fullscreen: the panel is small in the test layout.
- `SCHEMA_VERSION` is 39 (`Global::statistics`).
