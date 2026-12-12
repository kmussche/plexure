# 0043 Scope paths are written without a leading slash

- Status: accepted
- Date: 2026-12-11
- Commit: feat: scope paths have no leading slash, and the Logging tab names the scope it shows
- Replaces: 0031, on how a path is written

## Context
0031 wrote paths as `/parent/child` and resolved a relative path from the top, so the
slash said nothing.

## Decision
A path is written `Default/tuning`, in the UI, the command line's output and help, and
the documents. A leading `/` is still accepted and ignored.

## Consequences
Paths always start at the top; there are no relative ones.
