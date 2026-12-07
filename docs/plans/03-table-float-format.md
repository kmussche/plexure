# 03 Float format per table tab

## Goal

A table tab (data frames, arrays, stored results) has a float format in its bar:
"Auto" (as now), a fixed number of decimals, or scientific notation with a number of
digits. It applies to the float columns of that tab and is kept across restarts.

## Decisions

- Per tab, for all tables (data frames, `ArrayTable`s, stored results), as agreed.
- Formatting is done in Rust from the cell text, not in the worker: cells are already
  text (`_worker._cell` uses `str()`, which round-trips for Python and numpy floats),
  so the worker and the protocol do not change and stored results work the same way.
- Formats: `Auto`, `Fixed(decimals)`, `Scientific(digits)`; decimals/digits 0–15.
  `nan`, `inf`, `-inf`, empty cells and text that does not parse stay as they are.

## Design

- `crates/plexure-core/src/table.rs`:
  - `pub enum FloatFormat { #[default] Auto, Fixed(u8), Scientific(u8) }` (serde).
  - `impl FloatFormat { pub fn apply<'a>(&self, cell: &'a str) -> Cow<'a, str> }`:
    `Auto` returns the cell; else parse as `f64`, format with `{:.n$}` or `{:.n$e}`.
  - `Column::is_float(&self) -> bool` from `dtype`: polars (`Float32`, `Float64`),
    numpy (`float16`, `float32`, `float64`, `longdouble`), and whatever dtype text the
    stored tables give float columns (check `engine/stored.rs` / `stored_page` for the
    exact text and include it). Complex numbers are not float.
- `crates/plexure-ui/src/table_view.rs`:
  - `TableView` gets `float_format: FloatFormat` (serialized, so kept per tab).
  - The tab bar: a small menu button "0.00" with the three choices and a drag value for
    the digits, shown only if some column `is_float`.
  - Where cells are laid out (`Drawn`, the cell label), pass the text through
    `float_format.apply` for float columns. Right-align float columns when a format is
    chosen, so decimals line up.
  - Copying a cell copies what is shown.
- Bump `SCHEMA_VERSION` (`saved.rs`): `TableView` is stored.

## Tests

- `table.rs` unit tests: `Fixed(2)` of "0.1" → "0.10", of "1e-10" → "0.00",
  `Scientific(3)` of "12345.678" → "1.235e4", "nan"/"inf"/"" unchanged, non-numeric
  unchanged; `is_float` for the dtype texts.
- kittest: a table tab with a float column, choose Fixed(1) → the cell shows the
  formatted text; an int column is unchanged.

## Docs

- Spec, table tabs: the float format.
- Guide: one line where table tabs are described.

## Out of scope

- A default format set in code (`@node(...)` or `Parameter`), thousands separators,
  formats for structured values in the value view.

## Done

As planned, with these details: the dtype texts recognised are `Float32`, `Float64`
(also what stored floats give), numpy's `float16/32/64`, `longdouble`, `float128`; the
menu button shows "Floats" for Auto and a sample (`0.00`, `0.000e0`) otherwise, with the
digits in a drag value inside it. `SCHEMA_VERSION` is now 27. The example is a note in
`examples/arrays.py` (its float arrays), no new example file.
