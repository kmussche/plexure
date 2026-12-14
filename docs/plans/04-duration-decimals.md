# 04 Decimals of durations shown as totals

## Goal

A table whose durations are shown as "Total s" (or ms, µs, ns) can say how many
decimals they have: `93784.500` with 3.

## Decisions

- A setting of its own for durations, in the Times menu, not the float format of the
  table: scientific notation is of no use for durations, and floats in scientific
  notation must not turn durations into it. (The maintainer offered this or sharing the
  float format, and noted that scientific is probably never wanted; the choice between
  them is the agent's.)
- "Auto" (the default) writes them as now, exactly and as short as they are.
- It applies to the four total formats only; the menu offers it only while one of them
  is chosen.

## Design

- `plexure-core/src/table/temporal.rs`: `TimeFormats::duration_decimals: Option<u8>`, at
  most `FloatFormat::MAX_DIGITS`. Rounded from the integer (`i128`), not through `f64`,
  so that large nanosecond counts stay exact.
- `plexure-ui/src/table_widget.rs`, `times_menu`: "Auto" or a number of decimals below
  the duration formats. `TableSettings` is shared, so Statistics gets it too.
- Saved with the tab (and globally for Statistics): bump `SCHEMA_VERSION`.

## Tests

Core: rounding up and down, negative values (no `-0.000`), large `ns` values, "Auto"
unchanged. `egui_kittest`: choosing decimals changes the cells.

## Docs

Spec (formats of temporal columns).

## Done

As planned.
