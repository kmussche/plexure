# 05 Times of day in the viewer's zone, and a time zone for tables

## Goal

- The Runs tab's "Started" (and the time of log records) is in the local time of whoever
  looks: of the browser for the web UI, of the system for the native UI and the CLI.
- The Times menu of a table has a time zone: a column in `Europe/Amsterdam` or `UTC`
  can be read as local time, as UTC or in a named zone.

## Decisions

- The maintainer: Runs must show the system's local time, not UTC, and tables should
  have a time zone selector.
- Times of runs and logs travel as instants and are written where they are shown.
  Today they are written as text by the session (`time_of_day` in
  `plexure-cli/src/session.rs`) and by the worker (`_logging.py`), in the zone of that
  process: a server in UTC shows UTC to everyone. (Agent's.) No selector for these two.
- Tables: "As in the data" (default, what it does now), "Local", "UTC" and another zone
  picked from a searchable list. It replaces the checkbox "in UTC", and is kept per tab
  like the other formats. (Agent's.)
- Datetimes without a zone are civil times and are never converted.

## Design

- `plexure-core/src/history.rs` (`RunRecord::started`), `state.rs` (`Run::started`),
  `logs.rs`: an instant (milliseconds since the epoch) instead of text. `_logging.py`
  sends `record.created`.
- `plexure-ui` (`runs_view.rs`, `log_view.rs`): written with `jiff` in the system zone.
  In the browser `jiff` needs its way of asking the browser for the zone (its `js`
  feature; check the docs of the version used).
- CLI reports (`command.rs`, `plexure runs` and logs): written by the client process, so
  in its zone. `command.rs` stays pure: the zone is an argument.
- `table/temporal.rs`: `TimeFormats::utc: bool` becomes a zone choice. A zone which
  cannot be found falls back as an unknown column zone does now.
- `table_widget.rs`, `times_menu`: the choice, shown while there is a zoned column; the
  list with `pick_list.rs`.
- Bump `SCHEMA_VERSION`.

## Tests

Core: each choice over a zoned column, across a change to summer time; naive unchanged.
UI: a run record shows in a given zone (inject the zone, do not depend on the
machine's). Playwright: the browser with a `timezoneId` shows "Started" in it.

## Docs

Spec (Runs, Logging, temporal columns), guide where it names "in UTC".

## Done

As planned, with the fields named `started_ms` and `time_ms`. The browser is asked for its
zone by `jiff`'s `js` feature, which the Playwright test checks with a `timezoneId`.
