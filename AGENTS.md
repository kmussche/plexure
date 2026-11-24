# Agent Instructions

This document provides guidelines for AI agents working on this project.

## What plexure is
Functional specification is still to come. What is fixed so far:
- A **Python library** `plexure` and a **tool** `plexure` (CLI, native egui app, web egui app).
- Meant to be used with Python, but as much as possible is written in Rust.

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
- `plexure-py`: PyO3 bindings (module `plexure`). Packaged via `pyproject.toml` (maturin).
- `plexure-ui`: the egui UI (`PlexureApp`), shared by native and web. Tested with `egui_kittest`.
- `plexure-web`: wasm entry point + `index.html`; only compiles real code on `wasm32`.
- `plexure-cli`: the `plexure` binary (`ui`, `web` subcommands, more to come). `plexure web` serves the wasm bundle embedded at compile time (`build.rs` picks `$PLEXURE_WEB_DIST`, else `target/web-dist`, else a placeholder page).
- `tests/lib/`: pytest tests of the Python library. `tests/e2e/`: Playwright browser tests against `plexure web`.
- `nix/packages/`: `plexure` (default), `plexure-web` (wasm bundle), `plexure-py`. `nix/checks/`: clippy, clippy-web, cargo-test, pytest, e2e, vm. `nix/common.nix`: shared crane args.

## Development Workflow
Use `nix develop` (or direnv). Agents are encouraged to use the following commands for verification:
- `cargo build` / `cargo test --workspace`: compile and run Rust tests (UI tests are headless).
- `build-web`: build the wasm bundle into `target/web-dist` (then rebuild `plexure-cli` to embed it).
- `e2e`: build everything and run the Playwright tests locally.
- `nix flake check -L`: the full suite (clippy incl. wasm, Rust tests, pytest, Playwright e2e, VM tests). This is what Forgejo CI runs (`.forgejo/workflows`), so everything must be a nix check to run in CI.
- `nix fmt`: To ensure code style consistency.

Notes:
- New files must be `git add`ed (or tracked by jj) before nix can see them; nix only sees tracked files.
- When adding dependencies, use `cargo add` in the dev shell; keep `Cargo.lock` committed. Nix builds are offline.
- Native-only crates must not leak into `plexure-web` (wasm); `plexure-ui` depends on eframe without default features for that reason.
- Test new UI behaviour with `egui_kittest` in `plexure-ui`; use Playwright only for browser integration.

## Version Control (Jujutsu)
This project uses the Jujutsu VCS. 

- **Commit Messages**: Every time you make a change, you must update the current revision's description to reflect your work using **Conventional Commits** style (e.g., `feat: ...`, `fix: ...`, `chore: ...`). Use the command:
  ```bash
  jj describe -m "type: your commit message"
  ```
- **Constraints**:
  - Do **not** create new revisions (e.g., `jj new`) unless explicitly requested.
  - Do **not** perform any other jujutsu operations that modify the repository state or history, except for updating the description of the working copy, unless explicitly requested.
