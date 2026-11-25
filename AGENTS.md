# Agent Instructions

This document provides guidelines for AI agents working on this project.

## What plexure is
The functional specification is in `docs/specification.md`; keep it up to date. In short:
- A **Python library** `plexure` and a **tool** `plexure` (CLI, native egui app, web egui app).
- Meant to be used with Python, but as much as possible is written in Rust.

## Concepts
Plexure structures Python code as a **parameterized compute graph** (see `crates/plexure-core/src/graph.rs`):
- `@plexure.node()` turns an annotated function into a node of the *global* graph; `@plexure.bind(input=node_or_parameter)` (below `@node()`) binds inputs to other nodes or to a `plexure.Parameter(type)`. Unbound inputs are implicit parameters.
- The graph is acyclic by construction (bind only to existing nodes) and re-validated when loaded from JSON.
- The Python binding keeps the global graph (`plexure.graph()`, `plexure.graph_json()`, `plexure.clear_graph()`); the UI is informed through the graph JSON: `plexure.save_graph(path)` / `plexure.show(web=...)` → `plexure ui|web [GRAPH.json or script.py]` (the web server serves it at `/graph.json`).
- Reloading: the UI has a "Reload" button and a "Watch for changes" checkbox (which disables the button and reloads whenever the graph file changes; `plexure ui|web --watch` starts out checked). By default the graph is loaded once at startup. A script that fails to import never crashes plexure: the complete Python error is shown in the UI on top of the previous graph. The shared UI (`plexure-ui`) talks to a frontend-provided `Loader` trait; native loads in a thread (`plexure-cli/src/ui.rs`), the web UI asks the server (`POST /reload`, `POST /check` = reload if the file changed, `/state.json`; see `plexure-cli/src/web.rs`). The web build mirrors UI state into `data-*` attributes of the canvas (and toolbar widget positions) for the Playwright tests.
- Running nodes is not implemented yet.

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
- `nix/packages/`: `plexure` (default), `plexure-web` (wasm bundle), `plexure-py` (module for nix users), `plexure-wheel` (manylinux wheel + sdist for PyPI, built with maturin + zig; the wheel bundles the zig-built `plexure` executable in `python/plexure/bin/`, launched by `plexure._cli`). `nix/checks/`: clippy, clippy-web, cargo-test, pytest, examples (runs `examples/*.py` through `plexure web`), wheel (installs the built wheel offline and tests it), e2e, vm. `nix/common.nix`: shared crane args.

## Development Workflow
Use `nix develop` (or direnv). Agents are encouraged to use the following commands for verification:
- `cargo build` / `cargo test --workspace`: compile and run Rust tests (UI tests are headless).
- `build-web`: build the wasm bundle into `target/web-dist` (then rebuild `plexure-cli` to embed it).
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
