# 06 The float format also applies inside arrays

## Goal

The float format chosen for a table also writes the numbers inside array cells:
`[0.123456, 2.0]` becomes `[0.12, 2.00]` with two decimals.

## Decisions

- "Arrays" are Polars `List` and `Array` columns of a data frame. (The maintainer.)
  Their cells are text made by the worker (`str` of a Python list), which the format
  does not touch (`Column::is_float` is of the column's own type), and a table with no
  plain float column has no Floats menu.
- Structs are left as they are. (Agent's.)

## Design

- `plexure-core/src/table.rs`: a column whose dtype is a list or array of floats (at any
  depth) offers the float format, applied to each number in the cell's text. Only for
  float items: a list of strings is left alone, as are structs (mixed fields).
- A cell cut at `MAX_CELL` keeps its cut number as it is.

## Tests

Core: nested lists, `nan`, `inf`, `None`, a cut cell, a list of strings. `tests/lib`:
the text the worker sends for such columns.

## Docs

Spec (float format).

## Done

As planned.
