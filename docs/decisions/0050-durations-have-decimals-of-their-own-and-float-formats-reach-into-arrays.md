# 0050 Totals of durations have decimals of their own; the float format reaches into arrays

- Status: accepted
- Date: 2026-12-14
- Commit: feat: a number of decimals for durations shown as totals; feat: the float format also applies inside lists and arrays of floats

## Context
Durations shown as a total ("Total s") could not be rounded, and the cells of `List` and
`Array` columns are text made by the worker, which the float format did not touch.

## Decision
- Totals of durations have a setting of their own in the Times menu, "Auto" (exact and as
  short as they are) or a number of decimals, rounded from the integer, not through `f64`.
- The float format of a table also applies to each number in the cells of lists and arrays
  of floats, at any depth, in Rust on the cell text (0003). Structs and lists of other
  types are left alone, as is a number cut off at the end of a long cell.

## Alternatives
- Durations following the float format of the table: scientific notation is of no use for
  them, and floats in scientific notation must not turn durations into it.
- Formatting inside structs: their fields are mixed.

## Consequences
A large count of nanoseconds stays exact. A new format for floats has to work on the text
of a list as well as on a number.
