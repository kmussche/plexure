# Plans

How features are planned and built in sets: the maintainer and an agent agree on a
number of plans, agents implement them one after another on one branch, and when the set
is merged the plans are turned into decision records (`docs/decisions/`) and removed.
A set is underway (see "The set"); when it is merged, the next one starts at `01`.

## A plan

A file `NN-short-name.md` in this directory, numbered from `01` within the set, in the
order of implementation (simple to complex, and after what it needs). It says what the
user gets, what was decided, what changes where, how it is tested and which
documentation follows. It is not a substitute for reading the code it names. Sections:

- `# NN Title`, then `**Needs plans …**` if it builds on others.
- `## Goal`: what the user gets, with an example.
- `## Decisions`: what was agreed, with the alternatives turned down and why, and which
  were the maintainer's decisions. This is what becomes a decision record.
- `## Design` (and `## Changes`, `## Steps` for a large plan, one commit per step): what
  changes where, by file and type, as far as known.
- `## Tests`, `## Docs` (spec, guide, architecture, whitepaper, example), `## Out of
  scope` (or `## Later`).
- `## Done`, added by whoever implements it: what differs from the plan and why, or "as
  planned".

## The set

While a set is underway, this file has its table. The set underway makes reloading fast
(`feat/plans-fast-reload`):

| # | Plan | Size | Needs | Status |
|---|------|------|-------|--------|
| 01 | [Abandon outdated loads](01-abandon-outdated-loads.md) | S | – | done |
| 02 | [A spare worker](02-spare-worker.md) | M | 01 | done |
| 03 | [Automatic code versions](03-code-versions.md) | M | – | done |
| 04 | [Files and impure nodes](04-files-and-pure.md) | L | 03 | done |
| 05 | [Keep the cache over a reload](05-cache-over-reload.md) | L | 03, 04 | done |
| 06 | [persist with version="auto"](06-persist-auto-version.md) | L | 03, 04 | done |
| 07 | [Files a node names itself](07-track-file.md) | M | 04–06 | done |
| 08 | [Nodes tracked by value](08-tracked-by-value.md) | L | 07 | done |
| 09 | [Files which are not watched](09-unwatched-files.md) | M | 07 | done |

Status is one of `ready`, `done`, `hold` (do not start). The set is built on one branch,
`feat/plans-NAME`, with one pull request; its number goes here when it is opened. The
maintainer reviews and tests everything at the end; plans already merged (with a
release in between, say) stay until the set is finished.

## For whoever implements a plan

Take the **first plan whose status is `ready`**, only that one, and only if every plan
before it is `done`. Never start a plan on `hold`.

1. Read `AGENTS.md` (concepts and rules: jj, conventional commits, checks), the plan,
   and the decision records it touches (`docs/decisions/`).
2. Check the CI of the last push of the set's branch (Forgejo). If it failed, fix that
   first, in its own commit, and stop there; say so to the user.
3. Start on top of the branch: `jj git fetch && jj new feat/plans-NAME`.
4. Implement the plan with its tests and documentation. Do not change other plans'
   files; do not open another pull request.
5. In the same change, set the plan's status in the table to `done`, and add at the end
   of the plan file a section `## Done` with anything that differs from the plan and why
   (or "as planned").
6. `jj describe -m "<type>: <what the plan does>"` (conventional commit; one commit per
   plan, or one per step if the plan has steps, each described), then
   `jj bookmark set feat/plans-NAME -r @ && jj git push -b feat/plans-NAME`.
7. Report to the user what was done and what deviates. Do not continue with the next
   plan in the same session.

Also:
- Keep `docs/specification.md` and `python/plexure/guide.md` in step; the whitepaper
  (`docs/whitepaper.typ`) and architecture (`docs/architecture.typ`) where a plan says.
- New features get an example in `examples/` (run by the `examples` check).
- Anything stored by the UI that changes shape: bump `SCHEMA_VERSION`
  (`crates/plexure-core/src/saved.rs`). The database layout: `FORMAT` or
  `METADATA_FORMAT` (`crates/plexure-cli/src/results_db.rs`).
- Before pushing: `cargo test --workspace`, `cargo clippy --workspace --all-targets`
  (also with `--no-default-features`), `pytest tests/lib`, `ruff check && ruff format`,
  `basedpyright`, `nix fmt`. Leave `nix flake check` to CI.
- A plan which turns out wrong in some detail: follow the code, and note it under
  `## Done`. One which turns out wrong in a decision: stop and ask the user.
- Code, comments and documents other than plans do not mention plans by number: they
  are removed at the end. Refer to the specification or a decision record instead.

## Finishing a set

The last commit before the set's pull request is merged:

1. Records the decisions of every plan in `docs/decisions/` (one record per decision
   worth knowing before changing the code, numbered on from the last record), as built:
   with what `## Done` says changed, and the alternatives turned down.
2. Moves into the specification and the architecture what they should say and only a
   plan said (how features relate, for example), and replaces references to plans in
   `AGENTS.md` and elsewhere by sections of the specification or decision records.
3. Deletes the plan files and puts the table back to its one example row, so that the
   next set starts at `01` again.
