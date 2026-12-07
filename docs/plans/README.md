# Plans

Plans for features and fixes that are agreed but not built yet. A plan says what the
user gets, what was decided, what changes where, how it is tested and what
documentation follows. It is not a substitute for reading the code it names.

All plans are implemented in **one pull request** (#8, bookmark `feat/plans`), one plan
after another, each by an agent in a new session. The maintainer reviews and tests
everything at the end. The plan files stay until then; the last commit before merging
deletes `docs/plans/` (the specification and the guide describe the result).

## Order

Simple to complex, which is also the order of implementation. Status is one of
`ready`, `done`, `hold` (do not start). The details of 09 were settled with the
maintainer after 01–08. Plan 09 is done step by step (see its "Steps"), each step
reviewed by the orchestrating session before the next starts.

| # | Plan | Size | Needs | Status |
|---|------|------|-------|--------|
| 01 | [Edge inspection in the graph view](01-graph-edge-inspection.md) | S | – | done |
| 02 | [Clear starts a new table after a version error](02-clear-resets-persist-table.md) | S | – | done |
| 03 | [Float format per table tab](03-table-float-format.md) | S | – | done |
| 04 | [Watching imported project modules](04-watch-imported-modules.md) | S–M | – | done |
| 05 | [Stable layout of zoomed plotnine plots](05-plot-zoom-layout.md) | S | – | done |
| 06 | [Transform bindings](06-transform-bindings.md) | M | – | done |
| 07 | [Optional parameter nodes](07-optional-parameter-nodes.md) | M | – | done |
| 08 | [Database explorer](08-database-explorer.md) | M–L | 02 | done |
| 09 | [Parameter contexts (engine core)](09-parameter-contexts.md) | L | 01–08 | ready |
| 10 | [Parameter sweeps](10-parameter-sweeps.md) | M–L | 09 | ready |
| 11 | [Parameter values per tab](11-tab-parameters.md) | M | 09 | ready |
| 12 | [Overrides in bindings](12-bind-overrides.md) | L | 09, 06 | ready |
| 13 | [Parameter scopes](13-parameter-scopes.md) | L | 09, 11 | ready |
| 14 | [The name in text, and the package metadata](14-name-and-package-info.md) | S | – | ready |

```
01  02 ─► 08   03   04   05   06 ─┐   07
                                  │
09 ─┬─► 10                        │
    ├─► 11 ─► 13                  │
    └─► 12 ◄──────────────────────┘
```

09 to 13 share one idea: the engine computes nodes under more than one set of parameter
values at a time. Values come from a tree of *contexts* (the root is what the inputs
panel shows; a child sets some values and inherits the rest), and underneath, a node
with the values its result depends on is an *instance*, computed once for all contexts
which agree on them. 09 builds that; sweep combinations (10), tabs with fixed values
(11), overrides in code (12) and scopes (13) are contexts.

## For whoever implements a plan

Take the **first plan whose status is `ready`**, only that one, and only if every plan
before it is `done`. Never start a plan on `hold`.

1. Read `AGENTS.md` (concepts and rules: jj, conventional commits, checks) and the plan.
2. Check the CI of the last push of `feat/plans` (Forgejo). If it failed, fix that
   first, in its own commit, and stop there; say so to the user.
3. Start on top of the branch: `jj git fetch && jj new feat/plans`.
4. Implement the plan with its tests and documentation. Do not change other plans'
   files; do not open another pull request.
5. In the same change, set the plan's status in the table above to `done`, and add
   at the end of the plan file a short section `## Done` with anything that differs
   from the plan and why (or "as planned").
6. `jj describe -m "<type>: <what the plan does>"` (conventional commit; one commit
   per plan, or a few if the plan says so, each described), then
   `jj bookmark set feat/plans -r @ && jj git push -b feat/plans`.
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
