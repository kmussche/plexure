# 11 Export paths: a base directory, exports chosen per node, no silent overwriting

**Needs plan 10.**

## Goal

The exports of plan 10 work, but their paths are awkward to set up and may overwrite
files without asking. As built by plan 10: an export is enabled by typing a path in an
empty field, paths are relative to the directory of the script, and a file whose bytes
differ is replaced without asking (only identical bytes are left alone, as
"unchanged").

After this plan, in the job editor (and the "Export…"/"Add exporter…" dialog of a tab):

- The job has a **base directory**, chosen with the folder picker and shown as a path,
  by default the root (the directory the file browser shows, `--root`). Patterns are
  relative to it.
- Each target that can be exported has a checkbox **Export**. Checked, a text field
  for the **pattern** appears, empty with a grayed-out default that is used as long as
  the field is empty, for example `{node}/{method}_{frequency}.png`.
- A pattern that would not give each combination its own file is refused at once, in
  the editor: every parameter which takes more than one value in the job must have its
  placeholder in the pattern, in the file name or in a directory. "`{frequency}` is
  missing: the 5 values of frequency would write the same file."
- Patterns may have directories, with placeholders in them
  (`{method}/f{frequency}/spectrum.png`); directories are made as needed.
- A file which exists and would change is **not overwritten** until the user says so:
  the job lists it as waiting, with a confirm button per file and one for all files of
  the job, which look like the confirm button of `confirm=True` nodes.

## Decisions

All of these are the maintainer's (2026-12-08), except where said otherwise.

- **Base directory per job**: `Job::base: Option<String>`. `None` is the root of the
  session at the time of writing (so it follows a change of root), and is the default
  for new jobs and exporters from tabs. A chosen directory below the root is kept
  relative to the root, one elsewhere absolute (same idea as the export dialog's
  folder made relative to the script today). Web clients confined to the root may only
  choose and write below it (checked when saving, starting and writing, as today).
  Replaces "relative to the directory of the script" of plan 10. Jobs saved before
  (no `base`) get the root; acceptable as nothing was released with them.
- **Export per node is a checkbox, the pattern has a default**: an `Export` in
  `Job::exports` means the node is exported; its `path` may be empty, which means the
  default pattern. The default (implementer's choice of details): `{node}`, then
  `_{label}` for each parameter with more than one value in the job, in the order of
  the axes, then `_{index}` for a batch, then `.png`; for a job of one combination
  (an exporter from a tab) `{node}.png`. The UI shows it as the hint of the empty
  field; the default is worked out in `plexure-core` (one function, used by the
  checks, the writer and the UI), never stored, so it follows changes of the axes.
- **Uniqueness by placeholders**: a pattern must contain the placeholder of every axis
  with more than one value (and `{index}` for batches, as today). This is checked
  before the rendered paths are compared (the comparison stays, for values which
  become the same after `/`, `:`… are replaced). The UI shows the reason under the
  field and disables Save/Start while any export is refused.
- **Patterns stay below the base**: relative, no `..` components, no root or drive
  prefix; `/` separates directories in the template (values of placeholders never add
  directories, as their `/` and `\` are replaced already). Directories are made with
  `create_dir_all`, as today.
- **No silent overwriting**: when a file exists and its bytes differ, the session does
  not write it but keeps it **pending** (path and encoded bytes, in memory of the
  session, per job). Identical bytes are "unchanged", not pending; a new file is
  written at once. A pending file is written when confirmed, dropped when discarded,
  and replaced by a newer one for the same path (an automatic job going over its
  combinations again). Pending files are dropped with the job's pass (Cancel, a new
  start, deleting the job) and when the session shuts down. `ExportStatus` gets the
  number pending; `JobStatus` the list of pending paths (relative to the base, with
  the combination). Turned down: holding the combination's context until confirmed
  (keeps results and blocks the job's parallelism), and overwriting with a backup copy
  (leaves files the user did not ask for).
- **Confirming**: `UiAction::ConfirmExports { job, paths: Option<Vec<String>> }`
  (`None`: all of the job) and `UiAction::DiscardExports { job, paths }`, refused for
  confined clients like other job changes. The Jobs panel shows, under a job with
  pending files, a row per file with the `icons::CONFIRM` button (same look and hover
  style as the confirm button of `confirm=True` nodes in `live_view.rs`) and a
  discard button, and one "confirm all" with the same icon and the count. The tab's
  export dialog, while open, shows the same for its job. The CLI: `plexure job confirm
  ID [PATH…]` and `plexure job discard ID [PATH…]`, `plexure job` listing pending files.

## Changes

- `plexure-core/src/job.rs`, `job/export.rs`: `Job::base`, `Export::path` empty =
  default, `default_pattern(job, graph, export)`, the placeholder check in `check`/
  `resolve`, refusal of `..` and absolute patterns. `ExportStatus::pending`,
  `JobStatus::pending` (`PendingFile { path, combination }`). Jobs' state for
  pending files, cleared as above.
- `plexure-core/src/frontend.rs`: the two actions; `command.rs`: the CLI actions and
  their report.
- `plexure-cli/src/export.rs`: `write` returns "pending" instead of replacing a file
  whose bytes differ (a flag to overwrite for confirmed files); paths resolved against
  the base (root of the session or the job's). `session.rs`: keeps pending files per
  job, writes or drops them on the actions, root for `base: None`.
- `plexure-ui/src/jobs_view.rs`: base directory row (path text, folder picker of
  `path_dialog.rs`, "root" when `None`, a button back to the root), per exportable
  target the checkbox and, when checked, the pattern field with the default as hint and
  the reason of a refusal under it; Save/Start disabled while refused; pending files
  with confirm/discard and confirm all. `export_dialog.rs`: the same base directory
  and pattern field (default as hint), and the pending files of its job.
- `SCHEMA_VERSION` only if what the UI saves changes shape; jobs are in the results
  database as JSON: new fields with `#[serde(default)]`.

## Tests

- Core: default patterns (one combination, axes of one and of several values, batches);
  the placeholder check (missing one names it, present in a directory is fine, axes of
  one value need none); `..` and absolute patterns refused; a pending file replaced by
  a newer one; pending dropped on cancel and restart.
- `export.rs`: an existing file with other bytes is pending and untouched; confirmed it
  is written; identical bytes are unchanged; directories from placeholders are made;
  nothing is written outside the base (and the root for confined clients).
- Session: a job writing over existing files reports them pending; `ConfirmExports`
  with one path and with all writes them; `DiscardExports` drops them; confined
  clients are refused.
- UI (kittest): the checkbox shows the pattern field with the default as hint; a
  pattern without a varying parameter shows the reason and disables Save; base
  directory shown as root by default; pending files with confirm buttons, confirm all
  sends `ConfirmExports { paths: None }`.
- CLI: `plexure job confirm`.

## Docs

Spec ("Jobs", "Export from a tab"), guide ("Exporting images and plots": base
directory, default pattern, placeholders in directories, confirming), AGENTS.md (the
jobs bullet), the example's note in `examples/images.py` if it names paths.

## Out of scope

- Choosing per job whether to overwrite without asking.
- Other formats than those of plan 10; exporting tables.

## Done

As planned, with these details:

- The pending files (path, target and encoded bytes, `Held`) are kept by `Jobs` itself
  (pure, in `plexure-core`) per pass, not in a table of the session: `Jobs::exported`
  takes them with the answer of each task, `take_held`/`discard_held`/`confirmed` serve
  the two actions, and `restart`, `cancel` and a new start drop them with the pass. The
  session writes confirmed files at once, in the action (the bytes are in memory; the
  worker is not needed).
- `Job::default_pattern`, `Job::export_problems` (the reasons per export for the editor)
  and `default_pattern` in `job/export.rs` are the one place of the default; `check`
  gets the varying parameters with their number of values for the message.
  `sanitize` also turns the values `.` and `..` into `_`.
- The window of "Export…"/"Add exporter…" no longer closes when it sends the job: it
  goes on with the job (found as the new job with an export of its node) so that it can
  show the pending files, and closes when the job has finished with nothing waiting or
  failed, or when the session refused it. It is a heuristic in the UI only.
- `plexure job confirm|discard ID [PATH…]` are clap subcommands of `job`
  (`args_conflicts_with_subcommands`), `JobAction::ConfirmFiles`/`DiscardFiles`; they
  fail if no such file waits. The web server refuses the two actions to those who may
  not change the root, like `SaveJob`.
- No `SCHEMA_VERSION` bump: the UI saves nothing new; `Job::base` is in the job JSON of
  the results database with `#[serde(default)]`.
