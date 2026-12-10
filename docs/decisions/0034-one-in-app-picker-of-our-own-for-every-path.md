# 0034 One in-app picker of our own for every path

- Status: accepted
- Date: 2026-12-10
- Commit: feat: one file and folder picker for every path, in the native and the web UI

## Context
Paths were picked in two windows: one for `pathlib.Path` parameters and the base of
exports (typed folder, filter, listing by `files::browse`), one for the root (typed
folder, browsing, a history). Neither completed names, had a breadcrumb, keys, a save
mode or places. Paths are those of the machine of the session, so the browser's own
dialog cannot be used in the web UI (it gives contents, not server paths); the maintainer
chose one window drawn by egui for both frontends, and suggested trying `egui-file-dialog`
first, which would have meant moving to egui 0.38 (its 0.16 is for 0.37).

## Decision
- **Our own picker**, `plexure-ui/src/file_picker.rs`, replacing both windows: a
  breadcrumb, a typed path (typing a folder lists it, Tab completes, Enter opens), a
  filter, arrows, double-click, Escape, places (Home, the root, recent folders per kind of
  pick, saved in the global state), and the modes file, folder, either and save (folder
  and name, with extensions). The listing is still `UiQuery::Paths` (`files::browse`,
  confined for who may not change the root); `PathListing::top` tells the picker where the
  breadcrumb starts. The root is picked with `Paths` too, so `UiQuery::Folders` is gone.
- **`egui-file-dialog` was tried and not taken** (reading its 0.16 source and the
  criteria of the plan, no egui upgrade was made):
  - its `FileSystem` is synchronous and the dialog caches a directory when it loads it.
    Listings here arrive later (a query, over HTTP in the web UI), and there is no public
    way to make the dialog load again when an answer comes: `refresh` and
    `reload_directory` are private and `open` starts over (selection, history, filter).
    Without threads (wasm) the only way is to reopen the dialog on every answer;
  - it uses the local file system itself for some decisions (`Path::exists` for the
    overwrite question, `canonicalize` of typed paths, the parent of a typed file name),
    which is wrong when the session is on another machine and a way around the
    confinement the server enforces;
  - it has no completion, which the plan wants;
  - it would have meant moving egui, eframe, `egui_dock`, `egui_kittest`,
    `egui_commonmark` and `egui_extras` to their 0.38 releases (all exist) for a window
    which still needed a wrapper to fit.
- **Keys**: arrows move the selection unless the path or name field has the cursor; Enter
  opens the selection (or the first match of the filter); Tab in the path field
  completes; Escape closes.
- **Save mode** is part of the picker (`Mode::Save`, `FilePicker::for_saving`, returning
  folder and name) for what writes files; nothing uses it yet.

## Alternatives
- The OS dialog natively (`rfd`, the XDG portal): two behaviours, and a portal is not on
  every desktop. Turned down by the maintainer.
- Patching `egui-file-dialog` (a fork, or reopening on every answer): more code to keep
  than the window itself.
- Keeping `Folders` beside `Paths`: two queries for one listing; the root is a folder
  like any other.

## Consequences
- The recent roots moved into `recent_places` (a map by `PlaceKind`); `SCHEMA_VERSION`
  went up, so saved state of older versions is dropped as always.
- A new use of the picker is a `Purpose` and a constructor of `FilePicker`.
