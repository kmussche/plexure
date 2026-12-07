# 04 Watching imported project modules

## Goal

The reload settings' "highlight the button" and "reload" (`OnChange`) also react to
changes of the project's own modules which the script imports, not only of the script.

## Decisions

- "Project modules" are those the browser support already sends to Pyodide:
  `_worker._local_sources`: `.py` files of modules in `sys.modules` below the script's
  directory, not in hidden directories, `site-packages` or `dist-packages`, not plexure.
  One rule for both.
- The list is taken right after the import succeeded. Modules imported later (inside a
  node function) are not watched; the guide says so.
- After an import error the previous list is kept (plus the script), so that fixing the
  module which broke the import is noticed.

## Design

- `python/plexure/_worker.py`: split `_local_sources` into `_local_paths(script) ->
  list[Path]` (the selection) and the reading of the files. `Worker.load` adds
  `"sources": [str(path) for path in _local_paths(script)]` (absolute) to the `loaded`
  event, always, not only with browser nodes.
- `crates/plexure-core/src/protocol.rs`: `Event::Loaded { …, #[serde(default)] sources:
  Vec<PathBuf> }`.
- `crates/plexure-cli/src/source.rs`: `Fingerprint` becomes the fingerprint of a set of
  files: `pub type Fingerprint = Vec<(PathBuf, Option<(SystemTime, u64)>)>`, and
  `Source::fingerprint(&self, files: &[PathBuf]) -> Fingerprint` (the script first,
  then `files`, deduplicated). A missing file is `None` in its entry, so deleting a
  module counts as a change.
- `crates/plexure-cli/src/session.rs`: where the worker's `Loaded` is handled
  (`fn loaded`), keep `sources` in the state of the file (`Computed`, so that parked
  files keep theirs), and compute `loaded` from them. `check_changes`,
  `reload_if_changed` and the place at line ~1561 which sets `loaded` before a load use
  the kept list. On `LoadError` keep the previous list.
- Nothing changes in the UI or the web server: they ask the session.

## Tests

- `session.rs` tests (they run a real worker, see existing ones): script importing a
  module next to it; touch the module → `check_changes` reports changed; touch a file
  in a `.venv` next to it → not changed.
- `tests/lib/test_worker.py`: the `loaded` event has `sources` with the module and
  without `plexure` or an installed package.

## Docs

- Spec, reload settings: which files are watched.
- Guide: the reload paragraph, including the limit (modules imported inside nodes).

## Out of scope

- Reloading only the changed module (`importlib.reload`): a reload is a new worker.
- File system notifications (inotify): the timers of `Backend::watch` stay.

## Done

As planned, with these details: the list is not kept in a separate field of the
session but is the paths of the kept `Fingerprint` (`State::loaded`, `Computed::fingerprint`),
which so also survives parking. When a load succeeds, files watched before keep the
stamp taken when that load started (a change during the load is noticed); new ones get
the current stamp. The paths of another script are not used when another file is
chosen. Added `Source::exists`. The tests are `changes_of_imported_project_modules_are_noticed`
(`tests/cli.rs`, including the import error and a removed module) and
`test_loaded_lists_the_project_modules_the_script_imported`.
