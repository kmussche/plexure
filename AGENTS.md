# Agent Instructions

This document provides guidelines for AI agents working on this project.

## What plexure is
The functional specification is in `docs/specification.md`; keep it up to date. So is the user documentation in `python/plexure/guide.md` (shipped in the wheel, shown by `plexure docs` and the UI; `tests/lib/test_guide.py` runs its examples; the UI renders it with `egui_commonmark`; Python code is highlighted by the small highlighter of `egui_extras`, so keep `better_syntax_highlighting` and `syntect` off). In short:
- A **Python library** `plexure` and a **tool** `plexure` (CLI, native egui app, web egui app).
- Meant to be used with Python, but as much as possible is written in Rust.

## Concepts
Plexure structures Python code as a **parameterized compute graph** (see `crates/plexure-core/src/graph.rs`):
- `@plexure.node()` turns an annotated function into a node of the *global* graph; `@plexure.bind(input=node_or_parameter)` (below `@node()`) binds inputs to other nodes or to a `plexure.Parameter(type)`. Unbound inputs are implicit parameters.
- The graph is acyclic by construction (bind only to existing nodes) and re-validated when it is received from the worker.
- The Python binding keeps the global graph and the node functions (`plexure.graph()`, `plexure.clear_graph()`). `plexure ui|web SCRIPT.py` and `plexure.show()` import the script in a long-running worker (`python/plexure/_worker.py`, JSON lines, see `plexure-core/src/protocol.rs`). Graph JSON files are not an input format.
- The UI is a docking layout of tabs (`egui_dock`, `plexure-ui/src/dock.rs`): panels and one tab per opened table, image, plot or value. The views' `open` flags are the truth; `sync_dock` makes the tabs match. The file browser may only be left or right of the main area (the graph tab, else the documents).
- Without a script the file browser (`plexure-ui/src/file_view.rs`) picks one below `--root`; `plexure-core/src/files.rs` lists directories and refuses paths leaving the root (the web server relies on that).
- `@select(column=parameter)` (`Node::select`, no data dependency, but counted in `topological_order` and in what a node may set: `Graph::check_targets`) sets parameters from a clicked row of a data frame. The UI sends the row's position (`Backend::select_row`), the session asks the worker for the values (`Request::Row`), and the engine sets them at once and keeps the selection while the parameters have what it set (`plexure-core/src/select.rs`). Page requests carry the selection (`PageQuery::mark`), so that the worker says where the row is. Rows of stored results (also of `db` nodes without `@select`) restore the parameters upstream: the engine reads their key columns (`Results::read_keys`) without the worker (`Engine::select_stored`).
- `setter(parameter)` (`Binding::Setter`, no data dependency; `Graph::set_by` has what a node sets, with `select`) gives an input a function (`_setter.py`) which only works while `_interact.py` handles an event of the user (not ticks). What was set goes back with the frame (`Frame::set`), and the session gives it to the engine (`Engine::set_by_plot`) instead of the UI.
- Computing: `plexure-core/src/engine.rs` decides what runs (pure state machine, no threads or Python); `plexure-cli/src/session.rs` connects it to the worker and is shared by the native app and the web server.
- `@node(pyodide=True)` nodes are computed by the web UI in the browser (the native UI ignores it); only pyodide nodes can be bound to them, so data only goes server → browser. The server's engine leaves them alone (`Place::Server`); `plexure-core/src/browser.rs` (`Follower`, pure) runs them with an engine of its own per tab, from the server's snapshots, in a web worker (`plexure-web/pyodide_worker.js`) running `_worker.py` through `_browser.py` in Pyodide (no threads there: `Worker.spawn`). Inputs from server nodes are encoded by `_codec.py` (`POST /data`); `GET /browser` has the sources to import. Run ids of browsers start at `FIRST_BROWSER_RUN`. The reload settings choose `PyodideMode` for the session (`plexure-ui/src/reload_settings.rs`): off (the server's engine computes the pyodide nodes), one worker, or two, where a tab keeps a spare web worker which has the libraries imported (`Action::Prepare`, `_browser.prepare`) and takes over on the next `Action::Start`. The graph view marks pyodide nodes (`plexure-ui/src/pyodide_icon.rs`).
- Pyodide is not part of the plexure wheel but of `plexure-pyodide` (`nix/packages/plexure-pyodide*.nix`, `pyodide/`), pinned to the same version in the `pyodide` extra and containing plexure built for it (`nix/pyodide.nix`, `nix/emscripten.nix`). `nix/pyodide.json` is written by `scripts/pyodide-packages.py VERSION`; update the Emscripten with it.
- A session (`plexure-cli/src/session.rs`) keeps the worker and engine of every file shown (`Computed`; those not shown are `parked`) until shut down; run ids differ between engines. Likewise `browser.rs` keeps a pyodide worker per file, with at most one spare.
- `@node(cache=True)` keeps results in memory: the objects stay in the worker under the run which computed them, and the engine (`plexure-core/src/cache.rs`) decides by which parameter values they are found again and which runs the worker may forget. Recompute and Clear are counted (`Flushes`, in snapshots), so that browsers computing pyodide nodes drop what they keep too.
- `@node(db=True|"file"|"inline"|"compress", version=...)` keeps results in SQLite, read and written by Rust, not the worker: `plexure-core/src/database.rs` (pure) decides table names, columns, the fingerprint, why persistence is off and which file it is; `plexure-cli/src/results_db.rs` does the SQLite (and reads `.git` for the origin). The engine looks results up while scheduling; the worker is given a found one with `Request::Load` and sends what to store as `Output::value`. `float`/`int`/`bool`/`str` are values in the rows; data frames, arrays, images and structured values (`Node::stored_as`, decided by the binding) are turned into files or bytes by the worker (`_store.py`), which writes where `Request::Run::store` says before reporting the run done. Rust owns rows and files: `database.rs` decides which paths a row may name (nothing else is read or removed), `results_db.rs` removes them; the engine discards what is not stored and computes a node whose stored result fails to load. Bump `FORMAT` in `results_db.rs` when the layout of the database changes.
- `query(node)` (`Binding::Query`) gives a node the stored results of a `db` node as a data frame. It is no data dependency: `Graph::upstream_nodes`, `downstream_nodes` and `parameter_set` do not pass it (`edges` and so the order do; `query_set`/`query_dependents` are for it). The engine reads the rows of queried tables (`Engine::refresh`) after each write or clear, computes the dependents again when they changed and adds a digest of them to their cache keys (`Key::data`, columns `q:`); browsers get the digests with the snapshot. The UI shows stored results as a table tab (`Target::stored`, `PageQuery::stored`), answered from SQLite without the worker.
- Reloading starts a new worker, which replaces the old one only if the import succeeds; otherwise the complete Python error is shown and the previous graph keeps working. The UI has a "Reload" button, and a "Watch for changes" checkbox in its reload settings.
- Polars data frames (outputs only) stay in the worker: `Output` describes them and the UI fetches the rows in view with page queries (`plexure-core/src/table.rs`, `plexure-ui/src/table_view.rs`). Polars is optional; plexure must not import it itself.
- Images (`PIL.Image` objects, and arrays of `@image` nodes, outputs only) work like data frames: kept in the worker, which sends one image at a time as raw values; Rust parses `dims`, applies `vmin`/`vmax` and formats values (`plexure-core/src/image.rs`, `plexure-ui/src/image_view.rs`). numpy, Pillow, pydantic and matplotlib are optional like Polars; arrays are read through `numpy.asarray`, with nothing specific to torch or jax.
- `Parameter()` may limit values or offer choices (`value::Limits`; numbers are text there). The graph has those of explicit parameters; choices of primitive types are sent to the worker as their values, entered and restored as their labels. A node annotated `Parameter[T]` *defines* a parameter (`graph::Parameter::source`): inputs bound to the node are bound to it. That edge orders and lays out the graph but is no data dependency (`parameter_set`, `upstream_nodes`, `downstream_nodes` and so cache keys, Recompute and Clear do not pass it; `*_through_definitions` is for highlighting). The worker answers with `Output::parameter`; the engine applies it (`Engine::apply`), checks values, follows defaults until one is entered (`ParamState::entered`) and keeps the last limits while the node runs again. Parameters are added to the graph when first bound, so that returned ones are not.
- Enums, flags and `Literal`s: the binding records the `Choices` in the graph and keeps the Python values (`node_choices()`, for the worker); the UI and engine work with their names, the worker receives indices.
- Structured outputs (dicts, lists, tuples, pydantic models; outputs only): the worker snapshots their containers and the UI fetches the children of one value at a time (`plexure-core/src/tree.rs`, `plexure-ui/src/value_view.rs`). Data frames and images inside are addressed by their path in the tree and use the same windows. Which return annotations qualify is decided by the binding (`Node::displayable`).
- `logging` records are captured by wrapping `Logger.isEnabledFor`/`callHandlers` (`_logging.py`, without adding handlers) and kept per file (`plexure-core/src/logs.rs`); they are sent apart from snapshots (`Backend::poll_logs`, the `log` server-sent event).
- `@plot` sets a node's default `PlotSettings` (`plexure-core/src/image.rs`); `ImageView::plot` is only set once chosen in the UI.
- Changing the root is gated by `RootAccess` (`session.rs`), checked by the web server (including the `Host` header); `plexure web --allow-root-change` lifts it.
- The dark theme belongs to the session (`Snapshot::dark`): every run request says which colors figures are drawn in, the worker applies matplotlib's `dark_background` (`_worker.py`, `Theme`), and the engine runs nodes whose results had figures again when it changes.
- Matplotlib figures and plotnine plots are drawn by the worker (`savefig`, backend `Agg` by default) and then are images (`ImageInfo::figure`). That picture is what a plot which is not interactive shows. The worker keeps a pickled copy to draw them again as an `ImageQuery::plot` asks (another size, or SVG, which `image_view.rs` renders with usvg/resvg). Plot settings are per tab, in `ImageView`, chosen in the tab's bar.
- Interactive plots (the default, `PlotSettings::interactive`) work on the node's own figure, not a copy: the UI (`plexure-ui/src/plot_view.rs`) sends events, one request per plot at a time, and gets raw pixels back (`plexure-core/src/interact.rs`, which also merges events and previews pan/zoom; `_interact.py`). Frames follow their JSON line as bytes (worker pipe), are gzipped over HTTP and transferred from pyodide's web worker. The worker's matplotlib backend is `plexure/_backend.py`, whose timers only run when the UI sends ticks.
- While a node is computed again, its table/image/value tabs keep the previous result under a spinner (`value_view::NotThere`); the engine has told the worker to forget that run, so nothing more may be asked of it.
- `plexure agent setup claude|pi` installs `guide.md` as a project skill (`plexure-core/src/agent.rs`).
- State is kept across restarts: `plexure-ui/src/persist.rs` decides what (entries of JSON by key) and a `Store` per frontend keeps it (`plexure-cli/src/state_db.rs`: SQLite, written on a thread of its own; `plexure-web/src/db.js`: IndexedDB). **Increase `SCHEMA_VERSION` (`plexure-core/src/saved.rs`) whenever the shape or meaning of anything stored changes**; other versions are discarded, not migrated. A new session awaits `Restore` from the UI before running nodes with parameters (`Session::awaiting_restore`).
- The shared UI (`plexure-ui`) shows `Snapshot`s from a frontend-provided `Backend` trait; native reads the session directly (`plexure-cli/src/ui.rs`), the web UI is told snapshots by the server (server-sent events at `/events`, see `plexure-core/src/connection.rs`; `/state.json` for the first one) and sends `POST /parameter|/select|/unselect|/recompute|/clear|/reload|/check|/open|/shutdown|/theme|/pyodide-mode|/logs/clear|/restore|/files|/folders|/root|/table|/image|/interact|/value|/data`, `GET /stats|/browser|/pyodide/FILE`; answers are JSON, but `/image` is binary, see `ImageData::into_bytes`). With `?mirror` in its address, the web page mirrors UI state into `data-*` attributes of the canvas for the Playwright tests (not otherwise: it is work for every frame).

## Tech Stack
- **Language**: Rust (toolchain pinned in `nix/cranelib.nix`), plus Python for tests.
- **Python bindings**: PyO3 + maturin (abi3, Python >= 3.11).
- **UI**: egui/eframe (glow renderer), native and wasm.
- **Build & Environment**: Nix (Flakes) with [Blueprint](https://github.com/numtide/blueprint) and [Crane](https://github.com/ipetkov/crane).
- **Formatting**: `treefmt` (unified via `nix fmt` and `jj fix`).
- **VCS**: Jujutsu (`jj`).

## Project Structure
Cargo workspace in `crates/`; put logic in `plexure-core` and keep frontends thin.
- `plexure-core`: frontend-independent logic, shared by everything below.
- `plexure-py`: PyO3 bindings (native module `plexure._plexure`); the Python package lives in `python/plexure/` (re-exports + type stubs). Packaged via `pyproject.toml` (maturin).
- `plexure-ui`: the egui UI (`PlexureApp`), shared by native and web. Tested with `egui_kittest`.
- `plexure-web`: wasm entry point + `index.html`; only compiles real code on `wasm32`.
- `plexure-cli`: the `plexure` binary (`ui`, `web` subcommands, more to come). `plexure web` serves the wasm bundle embedded at compile time (`build.rs` picks `$PLEXURE_WEB_DIST`, else `target/web-dist`, else a placeholder page).
- `tests/lib/`: pytest tests of the Python library. `tests/e2e/`: Playwright browser tests against `plexure web`.
- `nix/packages/`: `plexure` (default), `plexure-web` (wasm bundle), `plexure-pyodide` (+ `-wheel`), `plexure-py` (module for nix users), `plexure-licenses` (third-party license notices), `plexure-wheel` (manylinux wheel + sdist, built with maturin + zig; the wheel bundles the zig-built `plexure` executable in `python/plexure/bin/`, launched by `plexure._cli`). `nix/checks/`: clippy, clippy-web, cargo-test, pytest, examples (runs `examples/*.py` through `plexure web`), wheel (installs the built wheel offline and tests it), e2e, vm. `nix/common.nix`: shared crane args.

## Publishing
Packages go to the PyPI registry of Forgejo Packages, not to PyPI. CI publishes a dev snapshot `X.Y.Z.devN` of every state of `main` which passes the checks and keeps the last 5; a `vX.Y.Z` tag publishes a release (`.forgejo/workflows/`, `scripts/publish.py`). `Cargo.toml` has the version of the next release, so bump it (and the `plexure-pyodide` pin in `pyproject.toml`) after releasing.

## Development Workflow
Use `nix develop` (or direnv). Agents are encouraged to use the following commands for verification:
- `just`: list the recipes in the `justfile`; `just run` (in the dev shell) builds what changed with cargo (`build-web`, `build-py`, `build-pyodide`) and serves the web UI on the examples; arguments go to `plexure web`.
- `cargo build` / `cargo test --workspace` (always `--workspace`: single packages do not build): compile and run Rust tests (UI tests are headless).
- `build-py`: build the Python module into `python/plexure/`; the Rust session tests and `pytest` find it there on their own, for `cargo run` use `PYTHONPATH=python cargo run -- web examples/basic.py`. Never export `PYTHONPATH=python` for the whole dev shell: it shadows the packaged module and breaks `nix run`.
- `build-licenses`: write the license notices (`cargo-about`, `about.toml`, `about.hbs`) into `target/`, to be embedded in the "About" window of dev builds; nix builds do this themselves (`nix/packages/plexure-licenses.nix`). A dependency under a license not listed in `about.toml` fails the build: check it before accepting it there.
- `build-pyodide`: build the Pyodide distribution into `target/pyodide` (for pyodide nodes: `PLEXURE_PYODIDE=$PWD/target/pyodide`), compiling plexure for it incrementally with maturin and the Emscripten of `nix/emscripten.nix`; the rest of it is `base` in `nix/pyodide.nix`. Rebuild after changing `python/plexure/` or Rust code it uses.
- `build-web`: build the wasm bundle into `target/web-dist` (then rebuild `plexure-cli` to embed it). Unlike the nix package it does not run `wasm-opt`, which takes a while.
- What is shipped (the nix packages `plexure`, `plexure-web`, `plexure-wheel`) is built with fat LTO (`shipEnv` in `nix/common.nix`). Cargo's release profile is left alone, so that local rebuilds stay quick.
- `e2e`: build everything and run the Playwright tests locally.
- `nix flake check -L`: the full suite (clippy incl. wasm, Rust tests, pytest, Playwright e2e, VM tests). This is what Forgejo CI runs (`.forgejo/workflows`), so everything must be a nix check to run in CI.
- `nix fmt`: To ensure code style consistency.

Notes:
- This repo uses jj only; never run `git` commands that modify state. Run any `jj` command (e.g. `jj st`) after creating files so nix flakes can see them (the repo is colocated with git, which nix reads).
- When adding dependencies, use `cargo add` in the dev shell; keep `Cargo.lock` committed. Nix builds are offline.
- Native-only crates must not leak into `plexure-web` (wasm); `plexure-ui` depends on eframe without default features for that reason.
- Test new UI behaviour with `egui_kittest` in `plexure-ui`; use Playwright only for browser integration.

## Version Control (Jujutsu)
This project uses the Jujutsu VCS. 

- **Commit Messages**: Every time you make a change, you must update the current revision's description to reflect your work using **Conventional Commits** style (e.g., `feat: ...`, `fix: ...`, `chore: ...`). Use the command:
  ```bash
  jj describe -m "type: your commit message"
  ```
- **Commit and push after every change**: once a change is done, move the `main` bookmark to the working-copy revision, push, and start a fresh revision for the next change:
  ```bash
  jj bookmark set main -r @ && jj git push -b main
  ```
  `jj git push` makes the pushed revision immutable and already creates a new empty working-copy revision; only run `jj new` if `jj log` shows none, so no stray empty revisions are left behind.
- **Constraints**:
  - Do **not** perform other jujutsu operations that rewrite history (rebase, squash, abandon of others' work, force pushes) unless explicitly requested.
