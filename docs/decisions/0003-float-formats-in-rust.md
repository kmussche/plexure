# 0003 Float formats are applied in Rust, to the cell text

- Status: accepted
- Date: 2026-12-07
- Commit: feat: float format per table tab

## Context
Table tabs (data frames, arrays, stored results) needed a float format per tab: as is, a
fixed number of decimals, or scientific notation.

## Decision
The format (`FloatFormat`: `Auto`, `Fixed(n)`, `Scientific(n)`, n up to 15) is applied
in Rust to the text of the cells (`table.rs`), for columns whose dtype is a float. Cells
are text already (`str()` in the worker, which round-trips Python and numpy floats), so
the worker and the protocol do not change, and stored results, which the worker never
sees, format the same way. What does not parse (`nan`, empty, text) is left as it is. The
format is kept per tab with the saved state.

## Consequences
A dtype that is not recognised as float is not formatted: the list of dtype texts in
`Column::is_float` has to follow new kinds of tables. No default format in code (a
`@node` option) yet.
