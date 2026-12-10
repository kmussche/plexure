# 0024 Jobs are background contexts of the session, kept in the database, and write exports

- Status: accepted; in part replaced by 0031 (combinations below the root)
- Date: 2026-12-08
- Commit: feat: jobs write images and plots to files
- Replaces: 0010

## Context
Sweeps (0010) filled the cache and the database for many values in the background. Users
also wanted images and plots written to files, once from a tab or whenever they change,
and automatic sweeps that work without a UI.

## Decision
What 0010 decided still holds, renamed: each combination is a `Priority::Background`
context below the root, dropped once its targets settled; every `confirm` node a job
would run, on any branch, must be included explicitly; no new combination while the
foreground is busy (maintainer's decision); the session runs them with pure core code
(`Jobs::advance` in `job.rs`); axes are kept by label and type, targets by name. Changed:

- **The name is "job"** (maintainer's decision), in code, UI, CLI (`plexure job`,
  `plexure sweep` a hidden alias) and docs.
- **An exporter is a job** (maintainer's suggestion): `Job::exports`, and an exporter
  made from a tab is a job of one combination whose axes freeze the values of the tab's
  context (`job::freeze`: the parameters the node depends on in use, with the conditions
  choosing its branches; not those nodes define). "Export…" runs it once, "Add
  exporter…" saves it as automatic. Priority, sharing of instances, `confirm`, starting
  over on reload and flushes then hold for exports without being built twice.
- **Targets with exports may be any node**: the export uses the result while the
  combination's context is held; targets without exports must still be `cache`/`persist`.
- **Kept in the results database** (maintainer's decision): the session keeps automatic
  jobs in the bookkeeping table `plexure_jobs` (made with the first job saved, also
  without `persist` nodes), so they work from the command line and for every browser.
  The UI saves none and `Restore` carries none.
- **The session writes the files, in Rust**, as it owns the files of results: when a
  combination's targets are done, `Jobs` makes `ExportTask`s and holds the context until
  each is answered; a thread of the session asks the worker as a tab would
  (`ImageQuery`, `ImageQuery::plot` at the export's size, Agg or SVG by the extension),
  encodes (`png`, `tiff`, SVG as is) and writes. Images are written as shown (`vmin`/
  `vmax`, 8 bits), whole results only, without overlays; interactive plots as the code
  draws them. Paths: 0025.

## Alternatives
- An exporter of its own beside jobs: everything jobs do built twice.
- Keeping "sweep" (odd for one combination from a tab) or "batch" (images have batches).
- Automatic jobs saved by the UI: they run only while a UI that saved them is connected.

## Consequences
- Confined web clients may not save jobs or write outside the root.
- No exports of tables or values, of overlays drawn into images or of the zoomed view.
