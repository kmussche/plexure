# 0015 Column widths are kept per tab and fitted to the rows in view

- Status: accepted
- Date: 2026-12-08
- Commit: feat: resize and fit table columns, hide the row numbers

## Context
Columns of table tabs had a width from their name and dtype only, and long values were
cut. Users wanted to resize them, fit them to their contents and hide the row numbers.

## Decision
- Widths are kept per tab by column name (`TableView::widths`, like `hidden`), between
  30 and 1000 points, saved; a column without one gets the width from its name and
  dtype. Hiding the row numbers is a checkbox of the tab ("Hide row numbers",
  `row_numbers_hidden`); selecting a row is unchanged.
- Fitting (a double-click on the edge of a header, or "Fit columns") measures what is in
  view: the header, the dtype and the cells of the page loaded.
- The table keeps its own grid, which scrolls by row number.

## Alternatives
- Asking the worker for the longest text per column: costly for large frames, and only
  an estimate of the width in a proportional font.
- `egui_extras::TableBuilder`, which has resizable columns: it would lose the scrolling
  by row number.

## Consequences
- A fit may be too narrow for rows further down; fitting again there widens it.
- Widths do not follow a renamed column; columns cannot be reordered by dragging.
