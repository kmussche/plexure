# 10 Jobs and exports: sweeps become jobs, which also write results to files

Sweeps are renamed **jobs** (step 1). This plan says "job" for the unified concept,
and "sweep" only for what the code calls so today.

## Goal

Images and plots are written to files the user names, once or whenever they change:

- **From a tab**: right-click the tab of an image or plot → "Export…" writes it once.
  "Add exporter…" saves an exporter that writes it again whenever it changes. Both use
  the values the tab shows at that moment (the root's, its scope's and its own fixed
  values), and those stay fixed: changing the inputs or the scope later changes
  nothing about the exporter. The path may name parameters:
  `exports/{node}_f{frequency}.png`.
- **From a job**: in the job editor (today's sweep editor), each target that returns an
  image or plot can get a path template. Each combination then writes its file, for example
  `exports/spectrum/{method}_{frequency}.svg` gives one file per combination. An
  automatic job keeps its files up to date: after a reload, Recompute or Clear it
  goes over its combinations again and rewrites what changed.

Formats follow the extension: `.png`, `.tif`/`.tiff` for images and plots, `.svg` for
plots only. Images are written as shown: `vmin`/`vmax` applied, 8 bits per channel.

## Decisions

- **An exporter is a job** (maintainer's suggestion): `Job` (today's `Sweep`) gets
  `exports`, and an exporter made from a tab is a job of one combination that fixes
  every parameter. "Export…" is that job run once, "Add exporter…" that job saved as
  automatic. Everything a sweep does today (background priority, giving way to the
  user, combinations sharing instances with the root and with each other, `confirm`
  nodes included explicitly, starting over on reload and flushes) then holds for
  exports without being built twice.
- **The name is "job"** (maintainer's decision): a background job goes over parameter
  values, computes nodes and writes files. Turned down: keeping "sweep" (odd for a
  single combination made from a tab) and "batch" (the image view already has batches
  of images). Step 1 renames the concept everywhere: code, UI, CLI (`plexure job`;
  `plexure sweep` stays as an alias for one release) and docs. "Export…" and "Add
  exporter…" stay the words in the tab's menu. Prose may still say that a job
  "sweeps" parameters.
- **Values are frozen when the exporter is made**: the session resolves the values of
  the tab's context (the client's context id as `Session::query_for` maps it) for the
  parameters the node depends on in use, including the conditions that choose its
  branches, and makes each an axis of one value. Parameters a node defines are not
  frozen: they follow from the others.
- **Targets with exports need not keep results**: decision 0010 limited targets to
  `cache`/`persist` nodes because other results would be dropped with the
  combination's context. A target with an export uses its result before that, so it
  may be any node. Targets without exports keep the old rule. A new decision record
  will replace 0010 when the set is finished.
- **Kept in the results database** (maintainer's decision), by the session: a
  bookkeeping table `plexure_jobs` (per script, the job as JSON, its id). It is
  created when the first job is saved, also for a file without `persist` nodes.
  Automatic jobs move there from the UI's saved state, so they also work from the
  command line and for every browser. The UI no longer saves them, and `Restore`
  carries none. Automatic sweeps saved in the UI's state today are dropped once (the
  `SCHEMA_VERSION` rule).
- **The session writes the files, in Rust**, as it owns the files of results. When a
  combination's target is `Done`, it asks the worker as a tab would: `ImageQuery` for
  pixels, `Pixels::rgba` with the info's range, encoded with `png` (already a
  dependency of `plexure-cli`) or `tiff`. For plots it asks `ImageQuery::plot` with
  Agg or SVG at the size saved with the export (the figure's own, or a fixed size; for
  an exporter from a tab, the tab's picture settings). The combination's context is
  dropped only after its files are written. A file whose bytes are unchanged is not
  rewritten.
- **Paths**: relative to the directory of the script. `{label}` is the value of a
  parameter as entered, with `/`, `\`, `:` and control characters replaced by `_`.
  `{node}` is the node. `{index}` is the image of a batch: every image is written,
  and a batch needs `{index}`. Directories are made as needed. Web clients confined to
  the root may only write below it (checked when the job is saved or started, and
  again when writing). Placeholders that name nothing, an extension that does not fit
  the node, or a template that gives two combinations the same path are refused when
  saving, with the reason shown.
- **What is exported** (v1): results that are images (`PIL.Image`, `plexure.Image`,
  `@image` arrays) and plots (matplotlib, plotnine, compositions), whole results only
  (not images inside structured values). Overlays drawn on images are not written.
  Interactive plots are exported as the code draws them, not at the tab's zoom.

## Steps

1. **Rename sweeps to jobs**: `sweep.rs` → `job.rs`, types (`Sweep` → `Job`, `Sweeps`
   → `Jobs`, `SweepStatus` → `JobStatus`, `SweepId`, `ResolvedSweep`, …), actions
   (`StartSweep` → `StartJob`, …), `Snapshot::sweeps` → `jobs`, `Run::sweep` and
   `RunRecord::sweep` → `job`, `Tab::Sweeps` → `Tab::Jobs` ("Jobs" in the View menu),
   `sweeps_view.rs` → `jobs_view.rs`, "Sweep…" in the node's menu → "Job…", the CLI
   command `plexure job` (`sweep` as a hidden alias; `command::SweepAction` →
   `JobAction`), `Session::sweep_command`, spec, guide, AGENTS.md, architecture.
   `SCHEMA_VERSION` goes up if saved names change (saved automatic sweeps, the dock's
   tabs). No change in behaviour. Decision 0010 stays as it is: the record replacing
   it at the end of the set uses the new name.
2. **Kept by the session in the results database**: `results_db.rs` reads and writes
   `plexure_jobs` (`FORMAT` goes up if that is the layout rule for new bookkeeping
   tables). `database/inventory.rs` classifies it as internal. `Computed::jobs` is
   loaded from it when a file is first shown. `UiAction::SetJobs` becomes
   `SaveJob(Job)` and `DeleteJob { id }`, refused for confined clients who may
   not change the root. `Restore::jobs` and the UI's saving of jobs
   (`persist.rs`) go, and `SCHEMA_VERSION` goes up. The CLI may save a job
   (`plexure job … --save`).
3. **Exports**: `job.rs` gets `Export { node: String, path: String, plot:
   Option<PlotRender> }` and `Job::exports`. Its checks (`resolve`): exportable kind,
   extension, placeholders, paths unique over the combinations. The target rule is
   relaxed for exported nodes. `Jobs::advance` holds a combination until its
   exports are written, and `JobStatus` gets per export the number written,
   unchanged and failed, plus the latest failures. The session (or a module
   `export.rs` in `plexure-cli`) asks for pictures, encodes and writes them. Errors
   (path, encoding, the worker) fail that export of that combination, not the job.
4. **UI**: the tab's context menu (`dock.rs`) gets "Export…" and "Add exporter…" for
   image and plot tabs, which open a small dialog: path template (with the folder
   picker of `path_dialog.rs`), size for plots, a preview of the first path. These
   send `StartJob`/`SaveJob` with `freeze: context`, and the session freezes the
   values. The job editor gets a path field per exportable target. The Jobs panel
   shows exports and their counts, and an exporter from a tab is listed by its tab's
   title.

## Tests

- Step 1: the existing sweep tests pass under the new names, and `plexure sweep`
  still works as an alias of `plexure job`.
- `job.rs`: templates with placeholders, unknown placeholders refused, extension
  against kind (SVG of an image refused), duplicate paths over combinations refused,
  `{index}` required for batches, sanitising of values. A frozen job has one
  combination with all parameters of the node in use.
- Session: "Export…" of a tab with fixed values writes one PNG with those values even
  after the root's value changes. An exporter saved from a tab is in the database,
  and after a restart of the session it is there again. Changing the code (reload)
  rewrites the file, and an unchanged result does not touch it (mtime). A job over
  2×2 values with an export writes 4 files named by the template. A plain node (no
  `cache`/`persist`) with an export is accepted as a target. A confined client cannot
  write outside the root. A TIFF and a PNG of a `uint16` image with `vmin`/`vmax`
  match `Pixels::rgba`. An SVG of a plot is a valid SVG document.
- kittest: the context menu of an image tab offers both entries, and a table tab
  offers neither. The dialog shows the first path. "Add exporter…" sends `SaveJob`
  with the tab's context to freeze.
- Database explorer: `plexure_jobs` is listed as internal and cannot be deleted.

## Docs

- Spec: "Sweeps" becomes "Jobs": exports, kept in the database, targets with
  exports. Guide: the section on sweeps becomes "Jobs", with "Exporting images and
  plots". AGENTS.md: the sweeps concept line, renamed.
  Architecture: the session writes export files.
- Example: an exporter-friendly image node in an existing image example, mentioned in
  its docstring. Exports need the UI or CLI, so the `examples` check is not affected.

## Out of scope

- Exports of tables (CSV, Parquet) and values. Overlays drawn into images. Exporting
  the zoomed view of an interactive plot. Colormaps for single-channel images (there
  are none in the image view yet).

## Done

As planned, with these differences: `plexure sweep` stays as a hidden alias of
`plexure job`; the export backend follows the extension (`Format::plot_render`); an
exporter from a tab whose result needs unconfirmed `confirm` nodes asks for them in the
dialog; `nix/checks/cargo-test.nix` has matplotlib for the export tests; the Mock of
`plexure_ui::testing` records the `freeze` it was given.
