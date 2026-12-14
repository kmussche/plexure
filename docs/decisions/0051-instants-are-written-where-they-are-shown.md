# 0051 Times travel as instants and are written where they are shown

- Status: accepted
- Date: 2026-12-14
- Commit: feat: times of day in the viewer's zone, and a time zone choice for tables

## Context
The session and the worker wrote the times of runs and log records as text, in the zone of
their process: a server in UTC showed UTC to everyone.

## Decision
- Run and log records carry milliseconds since the Unix epoch (`started_ms`, `time_ms`,
  also in `--json`). Each frontend writes them in its own zone: the browser (`jiff`'s `js`
  feature), the system for the native UI, the client process for the command line
  (`command.rs` stays pure: the zone is an argument).
- Zoned columns of a table have a choice per tab: "As in the data" (the default), "Local",
  "UTC" or a named zone. Datetimes without a zone are civil times and are never converted.

## Alternatives
- A zone selector for the Runs and Logging tabs: the viewer's own zone is what is wanted.

## Consequences
Nothing which is sent to a frontend writes a time of day as text.
