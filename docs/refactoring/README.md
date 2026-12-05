# Refactoring plans

Three refactorings that came out of reviewing `docs/architecture.typ` against
the code (December 2026). Each plan is self-contained and meant to be executed
by an agent step by step. **Do them in this order**:

1. Done: one `UiAction` / `UiQuery` / `UiReply` vocabulary between the UI and its
   frontend (`crates/plexure-core/src/frontend.rs`), in place of about 50 `Backend`
   methods mirrored by three implementations, 40 routes and the session. The names
   differ from the plan's `Action`, `Query` and `Reply`, which core already has.
2. [`02-engine-driver.md`](02-engine-driver.md): one pure `Driver` in
   `plexure-core` that connects an `Engine` to one worker. `Session` and
   `Follower` both use it instead of each having their own copy. Uses the
   `UiReply` type of plan 1.
3. [`03-engine-split.md`](03-engine-split.md): split `Engine` (34 fields) into
   sub-structs that own their state. Independent of 1 and 2: it can be done at
   any time.

None of them changes what the user sees, except one bug fix in plan 2
(step 0): a browser node shown by a plugin is refused at import. Each step of
each plan leaves the workspace compiling with all tests passing, and is
committed on its own.

**When a plan is finished, delete its file** in the same commit as its last
step, the documentation step. When the last plan is done, delete this
`README.md` and the folder too. Plans describe work to do. Once the work is
done, the code and the documentation describe the result, and a leftover plan
would only go stale.

## Conventions for every step

These come from `AGENTS.md`; follow it where it says more.

- Work inside `nix develop`.
- After each step:
  - `cargo test --workspace` (always `--workspace`).
  - `cargo clippy --workspace --all-targets -- --deny warnings`.
  - `cargo clippy --workspace --all-targets --no-default-features -- --deny warnings`.
  - For anything touching `plexure-ui`, `plexure-core` or `plexure-web`:
    `cargo clippy --package plexure-web --target wasm32-unknown-unknown --all-targets -- --deny warnings`.
  - `nix fmt`.
- If Python changed: `ruff check && ruff format`, `basedpyright`, `pytest`.
  The only Python changes these plans need are tests: the end-to-end tests of
  plan 1 and a pytest in step 0 of plan 2.
- Version control is `jj` only; never run `git` commands that modify state.
  For each step:
  - `jj describe -m "refactor: …"` (Conventional Commits).
  - `jj bookmark set main -r @ && jj git push -b main`.
  - Run `jj st` after creating files, so that nix sees them.
- Leave the full `nix flake check` (and with it Playwright `e2e` and the VM tests)
  to CI. Do not run heavy checks locally without asking the user first: the
  machine is small.
- Keep `docs/architecture.typ`, `AGENTS.md` and, where the plan says so,
  `docs/specification.md` in step with the code. Each plan's last step lists
  what to change.
- If a step turns out to need a change in behaviour, stop and ask the user. Do
  not slip it in.
