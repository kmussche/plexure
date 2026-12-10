# 13 Exports: picking the file, placeholders to click, the full path previewed

**Needs plans 08** (the scope of a job), **11** (exports of jobs in code show the preview
too) **and 12** (the picker's save mode).

## Goal
- "Export…" of a tab chooses its file the usual way: a "Browse…" button opens the
  picker in save mode (plan 12), which fills in the folder and file name.
- The placeholders that can be used (`{node}`, `{index}`, `{label}` and the parameters
  of the axes) are listed as buttons; a click inserts one at the cursor.
- The preview shows the whole path of the first file, base directory included, with the
  problems of the pattern next to it. The Jobs tab shows the same for each export,
  also for jobs in code (read only).

Example: in "Export…" of the `spectrum` plot the user clicks "Browse…", goes to
`out/figures`, types `spectrum.svg`, then clicks `{method}` to get
`spectrum-{method}.svg`; below it says `/home/me/project/out/figures/spectrum-fft.svg`.

## Findings
- `export_dialog.rs` ("Export…" once, "Add exporter…" saved; both a job of one
  combination with `freeze`) has the base directory row (`jobs_view::base_row`, with
  `path_dialog.rs`), a "File:" pattern field with the default pattern as hint, the
  placeholders as plain text, and "First file: …" relative to the base, then the
  warnings or problems of `Job::resolve`.
- `jobs_view.rs` (`export_row`) has a pattern field per image or plot target with the
  default as hint, and no preview per export.
- `ResolvedJob::path(graph, export, index)` renders a path; `export::base_dir` and
  `place` (`plexure-cli/src/export.rs`) make it absolute on the session's side.

## Decisions
- **"Browse…" next to the file field** (by convention; plan 12 decides the picker): a
  file picked in save mode sets the base directory to its folder and the field to its
  name, so the pattern stays relative to the base as `export::check` requires. Typing
  in the field works as now.
- **Placeholders as small buttons** under the field, inserting at the cursor (at the
  end if the field has no focus), with what each stands for on hover. Same in the
  dialog and in each export row of the Jobs tab.
- **The preview is the full path** of the first combination: the base directory made
  absolute as the session will (the root when `base` is `None`), then the rendered
  pattern; problems (`Job::export_problems`) and warnings beside it, in the colours used
  now. In the Jobs tab under each export row, for jobs in code read only.
- **The scope of an export of a tab** (with plan 08): "Export…" and "Add exporter…" make
  a job in the tab's parent scope, with the values the tab sets itself frozen into axes
  of one value (`freeze`, as now). Not the tab itself: a tab is closed at will, and a
  scope used by a job cannot be deleted.
- No new kinds of placeholder.

## Design
- `export_dialog.rs`: "Browse…" opens `FilePicker` in save mode (`purpose`: the
  export's file; extension filter `.png`, `.tif`, and `.svg` for plots); the
  placeholders row as buttons (a shared `placeholder_buttons(ui, &mut String,
  &[String])` in `jobs_view.rs` or a small module, keeping the cursor via
  `TextEditState`); the preview line uses `preview_path`.
- `preview_path(app, job, resolved, export)` (UI side): the absolute base needs the
  session's root (`Snapshot::root`) for `None` or a relative base; joined like
  `export::base_dir` does, without touching the disk.
- `jobs_view.rs`: `export_row` gets the buttons and the preview; jobs from code show the
  preview with the fields read only.

## Tests
`egui_kittest`: a placeholder button inserts at the cursor; the preview follows edits of
the field and of the base directory and shows the root when there is no base; a problem
of the pattern is shown beside the preview; "Browse…" with a picked file sets base and
name (with a `Mock` listing); the Jobs tab shows the preview of a code job's export.

## Docs
Spec "Exports of jobs" (the dialog and the Jobs tab), guide where exports are shown.

## Done
- As planned. "Export…" has a "Browse…" button beside the file field (`FilePicker::for_saving`,
  `Purpose::ExportFile`, extensions `.png`, `.tif` and `.svg` for plots, started in the base
  directory); the folder picked becomes the base (relative to the root when below it, by
  `base_of`) and the name the field. The save mode of the picker lost its `dead_code` allowances.
- The placeholders are buttons (`export_fields::placeholder_buttons`, in the window and in each
  export row of the job editor), inserting at the cursor kept in the field's `TextEditState`
  (at the end if the field was not used), `Job::labels` giving the labels of the axes.
- The preview is the whole path: `job::full_path(root, base, relative)` (pure, in
  `plexure-core`, text only) used by `export_fields::first_file`; the problem of the pattern
  stands beside it (`Job::export_problems`). `jobs_view::previews` shows it per export of every
  job in the Jobs tab, jobs of the code too (resolved with the parameters of the main scope,
  which is all the UI has there).
- "Export…" and "Add exporter…" make the job in the scope the tab is a leaf of
  (`ExportDialog::scope`, `None` for the main scope), with the values frozen as before.
- No new decision record: nothing was decided beyond the plan. Spec, guide and AGENTS.md updated.
- Tests: `egui_kittest` for insertion at the cursor, the preview following the field and the
  root, a refused pattern beside the preview, "Browse…" setting base and name, the Jobs tab
  previewing a code job's export; a unit test of `full_path`.
