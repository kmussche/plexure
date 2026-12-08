# 01 Table columns: resize, fit, hide the row numbers

## Goal

In a table tab (data frames, arrays, stored results) the user drags the right edge of a
column header to make the column wider or narrower. Double-clicking that edge fits the
column to its contents, and "Fit columns" in the "Columns" menu fits every column. The
same menu has "Row numbers", a checkbox that hides the column of row numbers on the
left. Widths and the checkbox are kept per tab, across restarts.

Example: a data frame with a column `path` of long file names shows `/data/run…`. A
double-click on the edge of its header widens it to the longest path in view.

## Decisions

- **Per tab, by column name** (`TableView::widths: BTreeMap<String, f32>`), like
  `hidden`. A column without an entry gets today's width (`column_width(name, dtype)`).
  Widths are kept between 30 and 1000 points.
- **Fitting measures what is in view**: the header, the dtype and the cells of the
  page loaded. The worker has the rest of the rows, and measuring all of them would
  need a query over the whole data frame. Turned down: asking the worker for the
  longest text per column (costly for large frames, and only an estimate of width in a
  proportional font anyway).
- **"Row index" is the column of row numbers** (`number_width` in `grid`): there is no
  other index. Hiding it changes nothing about selecting: a row is still clicked
  anywhere on it.
- The table keeps its own grid (rows are scrolled by row number, see the module
  comment of `table_view.rs`). `egui_extras::TableBuilder` has resizable columns, but
  switching to it would lose that scrolling.

## Design

- `crates/plexure-ui/src/table_view.rs`:
  - `TableView` gets `widths: BTreeMap<String, f32>` and `row_numbers_hidden: bool`
    (serde default: shown).
  - `grid`: widths from `view.widths` or `column_width`. In the header, a strip about 6
    points wide on the right edge of each column has `Sense::click_and_drag()` and the
    cursor `ResizeColumn`. Dragging changes the width, and a double-click fits the
    column. Measure with `ui.painter().layout_no_wrap` in the font of the cells, plus
    the cell padding, and also the header name with its sort arrow and the dtype line.
    While dragging, the scroll area must not pan. Check `ScrollArea::horizontal()`,
    which today scrolls with the drag.
  - Without row numbers, `number_width` is 0 and nothing is drawn there. The row
    stripes and the selected-row fill still span the whole row.
  - `columns_menu`: "Fit columns" (fits every column that is not hidden) and a
    "Row numbers" checkbox, above the list of columns.
  - `ShownTable` (used by tests) gets the widths drawn, so that tests can read them.
- `SCHEMA_VERSION` (`crates/plexure-core/src/saved.rs`) goes up: `TableView` is saved.

## Tests

- kittest: drag the edge of a header and the column gets wider. Save and restore the
  app state, and the width is still there. Double-clicking the edge of a column with a
  long text makes it wider than the default, and one with short texts narrower. "Fit
  columns" fits every column. Without row numbers, no cell shows the row number and
  the first column starts at the left edge, and clicking a row still selects it.

## Docs

- Spec, table tabs: resizing, fitting and hiding the row numbers.
- Guide: one line where table tabs are described.
- No example: nothing changes in Python.

## Out of scope

- Reordering columns by dragging. Widths that follow a column after it is renamed.

## Done

As planned, except:

- The "Row numbers" checkbox is labelled "Hide row numbers" (checked means hidden), like
  the field `row_numbers_hidden`.
- `ShownTable` also has `row_numbers` (whether the column was drawn), besides `widths`.
- Tests: the double-click on a header edge is not tested with kittest (it does not
  produce a double click with its simulated time steps); "Fit columns" uses the same
  measuring. Persistence is tested by a serde round trip of `TableView`.
- `SCHEMA_VERSION` is 32.
