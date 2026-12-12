# 0038 An export of a tab is a job of the tab's scope, not of the tab

- Status: accepted
- Date: 2026-12-10
- Commit: feat: exports pick their file with Browse…, placeholders as buttons, the full path previewed

## Context
With tabs as leaf scopes (0031) "Export…" and "Add exporter…" make a job, which needs a
scope. Its file was typed as a pattern relative to a base directory (0025), with no way
to browse and no whole path to check.

## Decision
- The job is made in the scope the tab is a leaf of, with the values the tab itself sets
  frozen into axes of one value.
- "Browse…" opens the picker (0034) in save mode and sets the base directory to the
  folder picked and the pattern to the name, so the pattern stays relative to the base.
- The placeholders are buttons which insert at the cursor, and the preview is the whole
  path of the first file (`job::full_path`, text only, no disk access), with the problems
  of the pattern beside it. The Jobs tab shows the same for each export of every job.

## Alternatives
The job in the tab's own context: a tab is closed at will, while a scope a job uses cannot
be deleted.

## Consequences
An exporter of a tab follows later changes in the tab's scope, but not later changes of
what the tab fixed.
