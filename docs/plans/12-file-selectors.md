# 12 One better file and folder picker, in the native and the web UI

## Goal
Every place that picks a path (a `pathlib.Path` parameter, the root folder, the base
directory of a job or export, the file of an export) uses one picker that works the way
file dialogs usually do: a path to type with completion, a breadcrumb, folders first,
a filter, recent places, double-click and keyboard. It is the same in the native and the
web UI.

## Findings
- There are two pickers: `path_dialog.rs` (values of `Path` parameters, and the base
  directory of exports with `for_export_folder`; a typed path field, a filter, the
  listing from `files::browse` through `UiQuery`, confined to the root for clients who
  may not change it) and `folder_dialog.rs` (the root: a typed path, browsing, the
  history `recent_roots`). Used from `live_view.rs`, `file_view.rs`, `jobs_view.rs`
  (`base_row`) and `lib.rs`.
- Paths are of the machine of the session. The web UI cannot use the browser's picker
  (it gives contents or handles, not server paths), so it needs Plexure's own dialog
  anyway; with `plexure web` on another machine that is the only correct one.

## Decisions
- **One in-app picker everywhere** (maintainer's decision): one dialog, the same in the
  native and the web UI, drawn by egui. Turned down: the OS dialog in the native
  app (`rfd`, XDG portal), with the own one as fallback: two behaviours, and the portal
  is not on every Linux desktop.
- **Behaves like a usual file dialog** (convention, as the maintainer asked for
  intuitive defaults):
  - a breadcrumb of the folder (each part a button) and an "up" button;
  - a path field: typing a folder lists it, Tab completes the name, Enter picks (a
    file) or enters (a folder);
  - the listing with folders first, then files, sorted by name, a filter field that
    narrows it as you type; arrow keys move, Enter and double-click open or pick,
    Escape closes;
  - "Recent" places on the side: folders picked from before, per kind of picker (the
    root's history `recent_roots` becomes one of them), saved in the global state;
  - modes: pick a file, pick a folder, or **save** (a folder and a file name field, for
    exports), with an extension filter where the caller has one (`.png`, `.tif`,
    `.svg`).
- **Try `egui-file-dialog` first** (maintainer's suggestion, MIT,
  github.com/jannistpl/egui-file-dialog): step 1 is a spike that decides between it and
  our own picker, by the criteria below; the decision record says which and why. What is
  known (read 2026-12-09):
  - 0.17 needs egui 0.38; 0.16 is the one for egui 0.37, which Plexure uses. **If the
    crate is taken, Plexure moves to egui 0.38 and 0.17** (maintainer's decision), with
    eframe, `egui_dock`, `egui_kittest`, `egui_commonmark` and `egui_extras` at their
    releases for 0.38; if one of those has none yet, 0.16 on egui 0.37 is used and the
    upgrade waits.
  - It has a `FileSystem` trait (`with_file_system`, `Send + Sync`), but **synchronous**
    (`read_dir`, `metadata`, `is_dir`, `get_disks`, `user_dirs`, `current_dir`, …).
    Plexure's listings come asynchronously (`UiQuery`, over HTTP on the web), so the
    trait would be served from a cache of listings: an unknown folder answers empty and
    asks for it, and the dialog is refreshed when the answer comes.
  - Nothing says it works on wasm32; it always depends on `sysinfo` (disks) and
    `directories`, which may not build or may misbehave there.
  - Modes pick file, pick several, pick folder, save (with overwrite confirmation);
    extension filters; pinned folders and quick access; search; keyboard navigation; a
    path to type, without completion; its state (pinned, last folders) is serde.
  Criteria, all needed: it builds for `plexure-web` (`clippy-web`) and the no-default-
  features check; the cached `FileSystem` lists without blocking in the web UI and the
  native one; confinement holds (`get_disks`, `user_dirs`, `current_dir` give the root
  for confined clients, and the server still refuses the rest); its license passes
  `about.toml`. If it does not work in the browser, or another criterion fails, the
  existing pickers are improved into the own picker below (maintainer's decision), with
  no egui upgrade for this. The own picker is the target either way: what the crate lacks, such as
  completion, is left out rather than patched in, if the crate is taken.
- Confinement is unchanged: `files::browse` refuses paths leaving the root for clients
  who may not change it, and the picker shows the root as the top of the breadcrumb for
  them.
- A decision record (one in-app picker everywhere; the crate or our own, per step 1).

## Steps
1. Spike `egui-file-dialog` 0.16 (on egui 0.37) against the criteria, locally, the
   browser first; commit only the outcome: the decision record. If it is rejected, say
   why to the user before going on with the own picker (step 3).
2. Only if it is taken: egui 0.38 and the crates above, then `egui-file-dialog` 0.17
   (one commit, `cargo test --workspace` and the clippy checks, web included, green).
3. The picker (the crate wrapped in `file_picker.rs`, or the own one below) and its
   callers.

## Design
- If the crate is taken: `file_picker.rs` wraps `egui_file_dialog::FileDialog` with a
  `FileSystem` over a cache of listings (`Arc<Mutex<…>>`, filled from the replies of
  `UiQuery`), and the recent places are its pinned/last folders (its storage saved in
  the global state). Otherwise:
- `plexure-ui/src/file_picker.rs` (new) replaces `path_dialog.rs` and `folder_dialog.rs`:
  `FilePicker { mode: Pick::File | Folder | Save { name }, purpose, dir, field, filter,
  listing, selected }`, opened by the callers with what to do with the result (`purpose`:
  a parameter's value, the root, a job's or an export's base, an export's file). The
  listing still comes from `UiQuery` (`files::browse`, and `Folders` for the root where
  that is what it uses today); completion is done on the listing of the folder typed.
- Recent places: `recent_places: BTreeMap<PlaceKind, Vec<String>>` in the global state
  (`persist.rs`), the most recent first, at most 10; `SCHEMA_VERSION` bump.
- Callers (`live_view.rs`, `file_view.rs`, `jobs_view.rs`, `lib.rs`, `export_dialog.rs`)
  open the picker instead of the old dialogs.

## Tests
`egui_kittest`: typing a folder lists it and Tab completes; the filter narrows; arrow
keys and Enter pick; a double-click enters a folder; the breadcrumb goes up; save mode
returns folder and name; recent places are listed and survive a restart; a confined
client cannot go above the root (with a `Mock` refusing as the server does).

## Docs
Spec (where `Path` parameters, the root and exports describe picking), guide where it
shows picking a path, the decision record.

## Done
- Step 1, the spike, was done by reading `egui-file-dialog` 0.16 (source from crates.io)
  against the criteria, without building a prototype, because it failed on the one which
  decides: its listing is synchronous, cached by the dialog when it loads a folder, with no
  public way to load again when an asynchronous answer arrives (`refresh` and
  `reload_directory` are private, `open` resets the state) and no threads on wasm. It also
  uses the local file system itself (`Path::exists` for overwriting, `canonicalize`), has
  no completion, and would have needed the egui 0.38 upgrade. So the own picker was built
  and no egui upgrade was made (see decision 0034). `egui-file-dialog` is not a dependency.
- `file_picker.rs` replaces `path_dialog.rs` and `folder_dialog.rs`. `FilePicker::ui` does
  not need the app (returns a `Step`), so tests drive it alone; `show`/`deliver` are the
  glue with `Purpose::{Parameter, Root, ExportFolder}`. Save mode (`Mode::Save`,
  `FilePicker::for_saving`) is there and tested but nothing calls it yet (plan 13 does).
- Deviations: a click selects and a double-click or Enter opens (the old windows opened on
  one click); the buttons are "Pick file", "Pick folder", "Pick", "Save"/"Replace"; the
  root is listed with `UiQuery::Paths`, so `UiQuery::Folders`, `FolderQuery`, `Folders` and
  `files::folders` are removed (`PathListing` got `top`: the highest folder that may be
  listed, the root for confined clients, which the breadcrumb starts at); the recent
  places are `recent_places: BTreeMap<PlaceKind, Vec<String>>` (kinds Root, Path, Export;
  `recent_roots()` is kept for the tests); `SCHEMA_VERSION` is 46.
- Tests: `egui_kittest` for typing and Tab, the filter, arrows and Enter, double-click,
  breadcrumb and parent, save mode, a confined client (the `Mock` refuses outside
  `MockState::confined`), recent places across a restart; pure tests of completion,
  breadcrumb and places; a CLI test that a confined web client gets only `Paths` below the
  root.
