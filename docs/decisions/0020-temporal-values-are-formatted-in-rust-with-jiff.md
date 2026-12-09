# 0020 Temporal values travel as integers and are formatted in Rust with jiff

- Status: accepted
- Date: 2026-12-08
- Commit: feat: dates, times and durations of tables shown exactly, with formats per tab

## Context
Dates, times, datetimes and durations in tables were the `str()` of Python objects,
which loses nanoseconds and differs between polars and numpy.

## Decision
- The worker sends the physical value as the cell text: days for `Date`, nanoseconds
  since midnight for `Time`, counts of the column's unit for `Datetime` and `Duration`;
  the dtype text says how to read it. Nulls and `NaT` are empty cells.
- Rust formats them (`plexure-core/src/table/temporal.rs`), like floats (0003), so
  stored pages, native and web agree. jiff (maintainer's suggestion, a workspace
  dependency) does dates, timestamps and time zones; durations are integer arithmetic on
  nanoseconds. A datetime without a zone is taken as UTC and shows none.
- Presets only, no strftime patterns (maintainer's decision), chosen per tab and per
  kind and saved; a zoned datetime may be shown in UTC.
- jiff uses the system's time zone database, its bundled one where there is none
  (`tzdb-bundle-always`; about 49 kB gzip in the wasm bundle).
- Sorting, selecting and finding rows stay in the worker; values a selected row sets
  stay text.

## Consequences
- No formats from code, no local time zone of the viewer, no temporal parameters or
  temporal values in structured values.
