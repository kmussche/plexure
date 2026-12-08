# 06 Dates, times and durations in tables

## Goal

Columns of type `Date`, `Time`, `Datetime` (any unit, with or without time zone) and
`Duration` of data frames, and arrays of `datetime64`/`timedelta64`, are shown
exactly, nanoseconds included. Each table tab offers a few formats per kind, in a
menu like the one of floats, shown only when the table has such a column:

| Kind     | Formats (first is the default)                                                       |
|----------|--------------------------------------------------------------------------------------|
| Datetime | `2024-03-01 12:34:56.123456` (digits as needed) · to seconds · ISO 8601 / RFC 3339 `2024-03-01T12:34:56.123+01:00` · Unix s / ms / µs / ns |
| Date     | `2024-03-01` · `Fri 1 Mar 2024` · Unix days                                           |
| Time     | `12:34:56.123456` · to seconds · since midnight s / ms / µs / ns                      |
| Duration | `1d 02:03:04.5` · `1d 2h 3m 4.5s` · ISO 8601 `P1DT2H3M4.5S` · total s / ms / µs / ns |

A datetime with a time zone is shown in its own zone, with its abbreviation in the
default format (`2024-03-01 12:34:56 CET`), and with a toggle "in UTC".

## Decisions

- **jiff represents the values** (maintainer's suggestion). It is already a dependency
  of `plexure-cli` and becomes one of `plexure-core` (a workspace dependency). Dates
  are `jiff::civil::Date`, times `civil::Time`, datetimes `Timestamp` (with
  `TimeZone::get` for a zone, into a `Zoned`), and durations `SignedDuration`.
  Formatting is done in Rust, like the float formats (decision 0003), so stored
  pages, the web UI and the native UI agree.
- **The worker sends the physical value**: the integer polars keeps (days for `Date`,
  nanoseconds since midnight for `Time`, counts of the column's unit for `Datetime` and
  `Duration`) as the cell text. Today it sends `str()` of the Python object, which
  loses nanoseconds and differs between polars and numpy. The dtype text
  (`Datetime(time_unit='ns', time_zone='Europe/Amsterdam')`, `Date`, `Time`,
  `Duration(time_unit='us')`, numpy `datetime64[ns]`, `timedelta64[s]`) says how to
  read it. numpy's `NaT` and polars' nulls are empty cells.
- **Presets, no strftime patterns** (maintainer's decision).
- **Per tab and per kind**, saved, like `FloatFormat`.
- **Time zones in the web UI**: jiff bundles the time zone database on wasm
  (`tzdb-bundle-platform`, on by default). Check how much the wasm bundle grows. If it
  is more than about 200 kB compressed, ask before going on. Natively the system
  database is used.
- Sorting, selecting rows and `find_row` happen in the worker and do not change. The
  values a selected row sets (`_selected`) stay text: no parameter type is a date.

## Design

- `crates/plexure-core/src/table.rs`:
  - `enum Temporal { Date, Time, Datetime { unit: TimeUnit, zone: Option<String> },
    Duration { unit: TimeUnit } }` and `Column::temporal(&self) -> Option<Temporal>`,
    parsed from the dtype texts above, polars' and numpy's (`Y`/`M`/`W`/`D`/`h`/`m`/`s`
    … units of numpy included, as far as `datetime64` allows).
  - `TimeFormats { datetime: DatetimeFormat, utc: bool, date: DateFormat, time:
    TimeFormat, duration: DurationFormat }` (serde, defaults as above), and
    `TimeFormats::apply<'a>(&self, temporal: &Temporal, cell: &'a str) -> Cow<'a,
    str>`: parse the integer and format it. A cell that does not parse, or a value out
    of jiff's range, is shown as it is.
- `python/plexure/_worker.py`: `Table.rows` sends temporal columns as
  `series.to_physical()` values (`str(int)`). The array table does the same for
  `datetime64`/`timedelta64` (`.view("int64")`, `NaT` as `None`), and its column dtype
  is the numpy dtype text. Check what `ArrayTable` sends as dtype today.
- `crates/plexure-ui/src/table_view.rs`: `TableView::time_formats: TimeFormats`. One
  menu "Times" in the tab bar, shown if a column is temporal, with a section per kind
  present (radio buttons) and the "in UTC" toggle. Cells of temporal columns go
  through `apply`, and are right-aligned for the numeric formats. Copying a cell
  copies what is shown.
- `SCHEMA_VERSION` goes up.

## Tests

- `table.rs`: each kind, unit (s, ms, µs, ns) and format, from known integers (for
  example `1709296496123456789` ns). A datetime in `Europe/Amsterdam` and in UTC.
  Negative values (before 1970). Nanoseconds kept. Text that does not parse is
  unchanged. `Column::temporal` for polars and numpy dtype texts.
- pytest: pages of a polars frame with `Date`, `Time`, `Datetime('ns', 'UTC')`,
  `Duration('ms')` columns and nulls send the physical integers. So does a numpy
  `datetime64[ns]` array with `NaT`.
- kittest: a datetime column shows the default format, then "Unix ms" after choosing
  it, and the choice is kept after save and restore.

## Docs

- Spec, table tabs: temporal columns and their formats. Guide: one line.
- Example: a temporal column in an example with data frames (for instance
  `examples/tables.py`, whichever exists), mentioned in its docstring.

## Out of scope

- Formats chosen in code (`@node`), strftime patterns, the local time zone of the
  viewer, temporal values in structured values and as parameters.

## Done

As planned, with these differences:

- Durations are formatted with integer arithmetic on nanoseconds, not `SignedDuration`
  (jiff is used for dates, time zones and their abbreviations).
- Unix formats (s, ms, µs) are exact decimals with the fraction as needed, not
  truncated integers; ns is the integer. Fractions of seconds are trimmed of trailing
  zeros everywhere (`.5`, `.123456`).
- The code is in `plexure-core/src/table/temporal.rs` (`Temporal`, `TimeUnit`,
  `TimeFormats` and the format enums); `Column::temporal` is in `table.rs`.
- numpy `datetime64` of years and months are supported (not `timedelta64[Y|M]`, which
  has no fixed length, nor units finer than nanoseconds); such columns stay as sent.
- A datetime without a time zone is taken as UTC and shows none.
- The jiff time zone database adds about 49 kB (gzip) of data to the wasm bundle, below
  the 200 kB of the plan; `clippy` for `wasm32-unknown-unknown` passes.
- `jiff` became a workspace dependency (`plexure-cli` uses it from there too), with
  `tzdb-bundle-always`: the system's time zone database comes first, the bundled one is
  there where there is none (the nix sandbox, slim containers).
- The kittest mock has `cells`, to give the text of the cells; the save/restore of the
  choice is a serialisation test in `table_view.rs`. `SCHEMA_VERSION` is 34.
- Example `examples/times.py` (new, as the existing ones have tests of their nodes).
