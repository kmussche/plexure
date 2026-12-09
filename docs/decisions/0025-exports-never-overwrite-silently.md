# 0025 Exports are relative to a base directory, unique by placeholders, and never overwrite silently

- Status: accepted
- Date: 2026-12-08
- Commit: feat: exports have a base directory, a checkbox and default pattern per node, and never overwrite silently

## Context
Exports (0024) were enabled by typing a path, relative to the script's directory, and
replaced files whose bytes differed without asking. The maintainer decided the following
(2026-12-08), except the details of the default pattern.

## Decision
- **A base directory per job** (`Job::base`): `None` is the root of the session when
  writing (so it follows a change of root) and the default; a chosen directory below the
  root is kept relative to it, one elsewhere absolute. Confined clients may only choose
  and write below the root.
- **Export per node is a checkbox, the pattern has a default**: an `Export` with an
  empty path uses `job::default_pattern`: `{node}`, `_{label}` per axis with more than
  one value, `_{index}` for a batch, `.png` (`{node}.png` for one combination). It is
  worked out in one place in `plexure-core` for the checks, the writer and the UI's
  hint, never stored, so it follows the axes.
- **Unique by placeholders**: a pattern must name every axis with more than one value
  (and `{index}` for batches), checked before the rendered paths are compared;
  `Job::export_problems` gives the editor the reasons, and Save/Start are disabled while
  any export is refused.
- **Patterns stay below the base**: relative, no `..`, no root or drive; `/` separates
  directories; values never add directories (`/`, `\`, `:`, `.`, `..` become `_`).
- **No silent overwriting**: an existing file with other bytes is not written but held
  (`Held`: path and encoded bytes), kept by `Jobs` per pass, in memory, until confirmed
  (`UiAction::ConfirmExports`, `plexure job confirm`) or discarded; a newer one for the
  same path replaces it, and a cancel, a new start or deleting the job drops it. Identical
  bytes are left alone; new files are written at once.

## Alternatives
- Holding the combination's context until confirmed: keeps results and blocks the job's
  parallelism.
- Overwriting with a backup copy: files the user did not ask for.
- Paths relative to the script's directory (0024 as first built).

## Consequences
- Held files are lost when the session ends. No choice per job to overwrite without
  asking.
- Jobs saved before `base` existed get the root (nothing with them was released).
