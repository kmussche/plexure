# Plan 3: split `Engine` into parts that own their state

Read `README.md` in this folder first. This plan does not depend on plans 1 and
2: it only touches `crates/plexure-core/src/engine.rs` and `engine/`, and
`Engine`'s public API stays as it is.

## Goal

`crates/plexure-core/src/engine.rs` is 5,479 lines:

- about 2,370 lines of code, with 108 functions;
- about 2,900 lines of tests, from line 2591;
- `engine/annotating.rs` (1,390 lines) and `engine/remembering.rs` (90 lines)
  beside it.

`struct Engine` has 34 fields, and every function can touch all of them. The two
submodules split the code into files, but not the state: they are `impl Engine`
blocks.

The fields fall into groups that are used together. This was measured by
listing, for every function, the fields it reads or writes:

| Group | Fields | Used by (examples) |
| --- | --- | --- |
| Parameters | `params`, `limits`, `recent`, `recent_store` | `resolved`, `last_resolved`, `resolved_all`, `params`, `check_entry`, `entries`, `saved_values`, `texts`, `run_params`, `remembering.rs` |
| Runs | `active`, `next_run`, `ended` | `start`, `end`, `abandon`, `is_stale`, `progress`, `stopping`, `cancel_all`, `interrupt`, `take_ended`, `ask_to_stop`, `is_cancellable` |
| Demand and debug display | `demanded`, `wanted`, `debug`, `displays` | `set_demand`, `needed`, `set_debug`, `is_debugged`, `drop_display`, `displays` |
| Memory (`cache=True`) | `memory`, `fresh` | `drop_memory`, `redo`, `store`, `stored`, `forget_unused` |
| Database | `database`, `missed`, `saved`, `tables`, `queries`, `digests`, `revision` | `set_database`, `disabled`, `data`, `store_to`, `load`, `save`, `discard`, `rebuild`, `read_queried`, `refresh`, `refresh_all`, `stored_page`, `stored_marks`, `stored_rows`, `stored_row`, `digests`, `follow_digests`, `stored_tables` |
| Metadata | `annotations`, `history` | `annotating.rs`: `read_annotations`, `records`, `apply_step`, `save_tables`, `revert_tables`, `metadata_status`, `step`, `forget_steps` |
| The engine itself | `place`, `graph`, `nodes`, `selected`, `requests`, `broken`, `held`, `dark`, `without_browsers`, `confirmed`, `flushes`, `warnings` | `schedule`, `next_state`, `done`, `failed`, `invalidate`, `recompute`, `set_graph_with`, `follow`, … |

After this plan, `Engine` holds the twelve fields of the last row and six
parts: `params: Params`, `runs: Runs`, `demand: Demand`, `memory: Memory`,
`stored: Stored` and `metadata: Metadata`. Each part lives in its own file
under `engine/`, has private fields, and keeps its own invariants. `Engine`
stays the coordinator: `schedule`, `next_state`, `done`, `failed`,
`invalidate`, `recompute` and the other functions that change several parts at
once.

## Rules for every step

- **Do not change `Engine`'s public API.** It is used by `session.rs`,
  `browser.rs`, `command.rs`, `state.rs`, `plexure-ui/src/testing.rs` and the
  tests. Public methods keep their names and signatures and delegate to the
  parts. Check after each step that nothing outside `crates/plexure-core/src/engine*`
  changed: `jj diff --stat`.
- **Do not change the engine's tests**, except moving them in step 0. They use
  only the public API (checked: no test touches a private field), which makes
  them the safety net here.
- **A part never calls `Engine`.** What it needs from the rest it takes as
  arguments, such as `&Graph` or `&[NodeState]`. What it would do to the rest it
  returns:
  - requests to send (`Option<Request>` or `Vec<Request>`);
  - runs to forget (`Vec<RunId>`);
  - a warning (`Option<String>` or `Result<_, String>`).

  The coordinator then pushes requests onto `self.requests` and warnings into
  `self.warnings`. This is what makes the parts testable alone, and keeps the
  borrow checker content.
- **No behaviour change.** Move code; do not rewrite logic. If a function does
  not fit one part cleanly, leave it on `Engine` and call the parts from it.
- Keep the doc comments with the code they describe.
- One step per part, committed on its own (see `README.md` for the checks).

## Steps

### Step 0: move the tests out

- Move `mod tests` (from line 2591 of `engine.rs`) into `engine/tests.rs`
  unchanged: `#[cfg(test)] mod tests;` in `engine.rs`, and `use super::*;`
  stays at the top of the new file.
- Commit: `refactor: the engine's tests in engine/tests.rs`.

### Step 1: `Runs` (`engine/runs.rs`)

```rust
#[derive(Debug, Default)]
pub(super) struct Runs {
    active: BTreeMap<RunId, Active>,
    next_run: RunId,
    ended: Vec<Ended>,
}
```

- Move or delegate:
  - `number_from` (the `next_run` part; `revision` stays where it is until step
    5) and `next_run`;
  - `abandon`, `is_stale`, `progress`, `stopping`, `cancel_all`, `interrupt`,
    `take_ended`;
  - the iteration of `active()`;
  - `is_cancellable(graph, run)`;
  - the bookkeeping of `start`: `Runs::start(node, key, loading, dark, debug: bool, name, params) -> (RunId, Option<RunId>)`,
    which hands out the run id and the debug id;
  - the `ended` push of `end` (the display part of `end`, `end_display`, stays
    on `Engine` until step 2);
  - `ask_to_stop`, returning the `Request::Cancel` to push.
- Reserving a ticket id for `NodeState::Blocked` in `next_state`
  (`self.next_run += 1`) becomes `self.runs.reserve()`.
- Commit: `refactor: Runs, the engine's runs underway`.

### Step 2: `Demand` (`engine/demand.rs`)

```rust
pub(super) struct Demand {
    demanded: BTreeSet<String>,   // names in view
    wanted: BTreeSet<NodeId>,     // lazy nodes asked for once
    debug: BTreeSet<String>,      // names with debug display
    displays: BTreeMap<NodeId, Display>,
}
```

- Move or delegate:
  - `set_demand`;
  - `needed(graph, nodes, order)`;
  - `is_debugged(graph, node)`;
  - `drop_display` (returns the runs to forget);
  - the `displays` getter;
  - the bookkeeping of `set_debug` and `displayed`. These also make requests
    (`Forget`, `Alias`) and new run ids: let `Demand` return what is to be done,
    and have `Engine` get ids from `self.runs`.
- `invalidate`, `resume`, `recompute` and `set_graph_with` touch `wanted`: give
  `Demand` small methods such as `want(node)`, `unwant(node)` and
  `clear_wanted()`.
- Commit: `refactor: Demand, what is in view and debugged`.

### Step 3: `Params` (`engine/params.rs`, and `remembering.rs` into it)

```rust
pub(super) struct Params {
    values: BTreeMap<ParamKey, ParamState>,   // today `params`
    limits: BTreeMap<ParamKey, Limits>,
    recent: BTreeMap<(String, String), Vec<String>>,
    recent_store: Option<Box<dyn RecentValues>>,
}
```

- Move:
  - `resolved`, `resolved_all`, `last_resolved(graph, key)`;
  - the building of `params()` (`Vec<Param>`);
  - `check_entry(graph, key, text)`, `entries`, `texts`, `run_params(graph, node)`
    and `saved_values(graph)`;
  - all of `remembering.rs` (`keeps`, `recent_of`, `load_recent`, `remember`,
    `forget_recent`, `set_recent_values`); then delete `remembering.rs`.
- Stay on `Engine`, calling `Params`, because they also look at `nodes` or
  schedule: `pending` and `value_of` (they read `nodes`), `apply`, `follow`,
  `release`, `set_parameter`, `set_parameters`, `reset_parameters`,
  `set_by_plot` and `prune_selections`. Move what in them only touches
  parameter state into `Params` methods, e.g. `Params::set(key, text) -> bool`
  (changed or not), `Params::reset(graph)`, `Params::release(graph, saved)`.
- `identity(graph, key)` (a free function) can stay where it is or move with
  `Params`.
- Commit: `refactor: Params, the engine's parameter values`.

### Step 4: `Memory` (`engine/memory.rs`)

```rust
pub(super) struct Memory {
    caches: BTreeMap<NodeId, Cache>,   // today `memory`
    /// Keys not to be found again, as they are being computed anew.
    fresh: BTreeMap<NodeId, Key>,
}
```

- Move:
  - `drop_memory`;
  - the cache half of `store` (`insert`, returning the dropped runs) and of
    `stored` (lookup by key and `dark`; also the `fresh` check);
  - the cache half of `redo` (the `active.discard = true` loop stays on
    `Engine`, through `self.runs`);
  - `contains(run)` for `forget_unused`;
  - `clear()` for `worker_lost` and `forget_stored`.
- Commit: `refactor: Memory, results kept by cache=True`.

### Step 5: `Stored` (`engine/stored.rs`)

```rust
pub(super) struct Stored {
    database: Option<Database>,
    missed: BTreeMap<NodeId, Key>,
    saved: HashMap<(NodeId, Key), RunId>,
    tables: BTreeMap<NodeId, StoredTable>,
    queries: BTreeMap<NodeId, Result<QueryData, String>>,
    digests: BTreeMap<NodeId, String>,
    /// Given to tables as they are read; apart between engines.
    revision: u64,
}
```

- Move:
  - `set_database`, `disabled`, `data`, `store_to`, `discard` and `rebuild`;
  - `load` and `save`, returning their warning instead of writing
    `self.warnings`;
  - `read_queried` and `refresh(graph, place, node)`, `refresh_all`;
  - `stored_page`, `stored_marks`, `stored_rows` and `stored_row`;
  - `digests`, `follow_digests` and `stored_tables`;
  - the `revision` part of `number_from`.
- `clear_results` stays on `Engine`, calling `Stored::clear(node) -> Option<String>`.
- `key()` reads `digests`: give `Stored` a `digest(node)` getter.
- `next_state` reads `queries` for `Binding::Query`: give `Stored` a
  `query_data(node)` getter.
- `targets_of`, `stored_row` and `select_stored` (selection of stored rows) use
  `database` and `selected`. `select_stored` stays on `Engine`; the reading
  goes through `Stored`.
- `forget_stored` becomes `Engine::forget_stored`, calling `clear()` on
  `Stored`, `Memory` and `Metadata`, and handling `flushes` and `warnings`
  itself.
- Commit: `refactor: Stored, the engine's database`.

### Step 6: `Metadata` (`engine/annotating.rs`)

- Turn the `impl Engine` of `annotating.rs` into a
  `pub(super) struct Metadata { annotations, history }` with its methods.
  Methods that need the database take `&mut Stored` (or `Option<&mut Database>`)
  as an argument. Methods that need the graph or `held` take them as arguments.
- What stays `impl Engine` in that file is the public API: `annotate`,
  `annotation_views`, `metadata_status`, `migrate_metadata`, `archive_metadata`
  and `annotation_data`. Each is a few lines delegating to `Metadata`, plus the
  scheduling they do.
- Commit: `refactor: Metadata, the engine's tables of metadata`.

### Step 7: documentation

- `docs/architecture.typ` §3, *Engine* paragraph: after "The engine also
  holds…", say that its state is split into parts (`Params`, `Runs`, `Demand`,
  `Memory`, `Stored`, `Metadata`, in `engine/`), each changed only through its
  own methods, and that `Engine` coordinates them in `schedule`.
- "Where to look", row "what runs when": `engine.rs` (`schedule`,
  `next_state`), `engine/stored.rs` and `engine/memory.rs` for where results
  come from.
- `AGENTS.md` mentions `engine/remembering.rs` (bullet `keep_recent`): now
  `engine/params.rs`. It also mentions `engine/annotating.rs` (bullet
  "Metadata"); that is still right.
- `just pdf`.
- Delete this plan (`docs/refactoring/03-engine-split.md`). If it is the last
  one left, delete `docs/refactoring/README.md` and the folder too.
- Commit: `docs: the engine's parts`.

## Done when

- `struct Engine` has the twelve fields of the last row of the table, plus the
  six parts.
- No part has a `pub` field. Each part's methods are `pub(super)`.
- `engine.rs` without tests is under about 1,300 lines, and no part is over
  about 700. These are guides, not rules.
- The engine's tests are unchanged apart from their move, and pass, like all
  other checks.
- Nothing outside `crates/plexure-core/src/engine.rs` and `engine/` changed,
  apart from documentation.

## Pitfalls

- **Borrowing.** Coordinators often hold a borrow of one field while changing
  another, e.g. `self.graph` while changing `self.nodes`. With parts this gets
  easier (disjoint fields), but avoid methods on `Engine` that take `&mut self`
  only to reach one part: call the part directly.
- **`schedule` clones the graph** (`let graph = self.graph.clone()`) to walk the
  order while changing state. Keep that pattern; do not try to remove the clone
  here.
- **Warnings are shared** by results, the database and metadata, which is why
  they stay on `Engine`. Parts return warnings, and only `Engine` writes
  `self.warnings`, so that `invalidate` and `forget_stored` can still clear them.
- **`Place::Browser`** changes behaviour in `key`, `refresh`, `recompute` and
  `is_cancellable`. When moving these, pass `place` as an argument, and do not
  store a copy in the part.
- **Line numbers in this plan are from December 2026**; search by name.
