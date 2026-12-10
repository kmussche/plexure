# 14 Debug display per node in a scope, and a row per display in Nodes

**Needs plan 08** (the tree of scopes in the session) **and plan 09** (the Nodes section).

## Goal
- Debug display is turned on for a node in a scope, and then holds in that scope and in
  everything below it (subscopes and tabs), not only at the root as now.
- Under a debugged node in Nodes, each displayed value has its own row, like a node's
  output: its text, and the button of its kind (table, image, plot, value) opening it in
  a tab. The 🐞 tab with all of them stays.

Example: with `/Default/tuning` selected, the user turns on debug display for `solve`.
Its runs in `tuning`, in `tuning/fine` and in the tabs below them keep what `solve`
displays. Under `solve` in Nodes are the rows `residual  0.003`, `matrix [📊]` and
`convergence [📈]`; clicking 📈 opens the plot of that display. In `/Default` itself
`solve` is not debugged and keeps using the cache.

## Findings
- **Debug is per node, at the root only:**
  - `UiAction::Demand { debug, context }` carries a set of names, but the session uses
    `debug` only for `ROOT_CONTEXT` (`session.rs`, "Debug display is of the root only").
  - `Engine::set_debug` keeps one set (`engine/demand.rs`).
  - `Engine::key` and `next_state` debug only at the root (`context == ROOT &&
    self.is_debugged(node)`).
- **A debugged node** has no cache or persist key, and its run keeps what it displays.
  Instances carry a `debug` marker (`engine/instances.rs`), so a debugged and a plain
  instance of a node are told apart, and contexts agreeing on values and on debug share
  one.
- **What a node displayed** is `Snapshot::displays: BTreeMap<NodeId, Display>` (of the
  root). `ContextSnapshot` has a context's node states but no displays.
- **How Nodes shows it**: one collapsible with a summary row and the 🐞 button (spec
  "Debug displays in the output table", `live_view.rs`). The 🐞 tab is the tree of all
  displays (`value_view.rs`, key `debug:<node>`), whose tables and images open by their
  path in the tree.

## Decisions
- **Per node, in a scope and below it** (maintainer's decision): debug display is turned
  on for a node (also one that shows nothing itself) in a scope. It then holds there and
  in every scope and tab below it, like a value inherited down the tree.
  - The entry in a node's menu applies to the selected scope.
  - Where it is inherited, the entry shows it on and disabled, with "on in
    /Default/tuning" on hover: it is turned off where it was turned on.
  - Tabs do not debug: a tab shows what a node computed in its context, and that node's
    run is a debug run when the node is debugged in a scope above the tab.
  - Turned down: one toggle per node for every scope; a toggle per scope that does not
    hold below it.
- **Never in jobs or hidden contexts**: combinations of jobs and the contexts of
  overrides do not debug, even below a debugging scope. Jobs keep storing results, and
  nothing is kept that no one shows.
- **Contexts share a debug run** when they agree on the node's values and both debug it,
  as the instance marker already makes them.
- **Kept with the scope** in the session's tree (plan 08): a scope's set of debugged
  nodes, by name.
- **A row per display** (maintainer's decision): under the node, one row per label in
  the order kept, with the value as text (as an output row shows it) and the button of
  its kind. "(+N not kept)" stays at the end. The 🐞 button for the whole tree stays in
  the node's row. Turned down: keeping the one summary row.

## Design
- **Core** (`scopes.rs` of plan 08): `Scope::debug: BTreeSet<String>`, and
  `ScopeTree::debugged(scope)`: the union up the tree.
- **Engine**:
  - `Demand` keeps debug per context (`set_debug_in(context, names)`,
    `is_debugged_in(context, node)`), for scope and client contexts only.
  - `Engine::key`, `next_state` and `set_debug` (with `let_go` and `drop_display` per
    context) use it.
  - What a context displays is the `Display` of the instance it resolves the node to.
- **Session**:
  - The tree gives each scope's context its inherited set.
  - Tab contexts get their scope's set.
  - Job and hidden contexts get none.
  - `UiAction::SetDebug { scope, node, on }` replaces `Demand::debug`.
- **Snapshots**: `ContextSnapshot::displays: BTreeMap<NodeId, Display>`;
  `Snapshot::displays` goes with the root.
- **UI**:
  - The menu entry and the Nodes list read the selected scope.
  - `live_view.rs` draws a row per display from the tree's children (`Displayed`), with
    the buttons of value rows.
  - The 🐞 tab and the tabs of single displays are tabs like others (leaves below the
    selected scope, plan 08) of the display tree by path.
  - The disabled 🐞 note in tabs with values (`tab_values.rs`) goes. `PlexureApp::debug`
    and `File::debug` go (the session keeps it).

## Tests
- **Engine**:
  - debug in a scope runs the node there and in a scope below it without a cache key,
    while a sibling scope uses the cache;
  - two contexts with equal values and debug share the run;
  - a job's combinations below a debugging scope never debug;
  - turning debug off in a scope drops only the displays of that scope and below.
- **Session**: `SetDebug` in a scope, kept across a restart.
- **`egui_kittest`**:
  - the toggle applies to the selected scope, and is on and disabled where inherited;
  - a row per display with the right button;
  - a table display opens its table tab.

## Docs
- Spec: "Debug display", "Debug displays in the output table" and "Scopes"; debug is no
  longer "of the root only".
- A decision record: debug per node in a scope and below, never in jobs.

## Done
- Built as planned; decision 0035. Spec, guide, AGENTS.md, architecture and whitepaper updated.
- Deviations:
  - The engine has a debug set per context and no inheritance of its own: the session works
    out the union up the tree (`ScopeTree::apply_debug`, called from `apply_scope_demands` and
    after a client sets a context) and calls `Engine::set_debug_in`. Contexts of jobs and
    hidden ones ignore it.
  - Displays are kept per (context, node) in the engine (`Engine::displays_in`);
    `Engine::displays()` is the main context's. `Instance::debug` became the list of debugged
    nodes of a node and what it takes from, as a flag of the node alone let contexts which
    differ upstream share an instance (found by the settling tests, which now also set debug
    in random contexts and have the scripted worker send `Event::Debug`).
  - The 🐞 button is in the header row "🐞 displays (N)" under the node, not in the node's row.
  - `Displayed::dropped` (worker) says how many displays were not kept, for "(+N not kept)".
  - `ScopeSnapshot` has `debug` (set there), `debugged` (in effect) and `displays`;
    `ContextSnapshot::displays` is for tabs. The browser `Follower` takes its debug set from
    the main scope's `debugged`.
  - `SCHEMA_VERSION` is 47 (`File::debug` is gone: the session keeps it).
- Tests: engine (debug in a context runs there and below without a cache key while a sibling
  uses the cache; contexts with other values keep displays of their own and turning off drops
  only one's; jobs never keep displays) and the settling properties with debug; `egui_kittest`
  (toggle in the selected scope, inherited entries on and disabled, a row per display with its
  button, a table display opens its tab); a session test (kept across a restart).
- Found when checking in the web UI: a context which came to a debugged result of another (a
  tab opened below a scope which debugs) got no display, as only the run reporting it gives
  one; `Engine::adopt_displays` (end of `schedule`) gives it the display of that run. And the
  tabs of displays had no context (`tab_node` is `None` for them), so they read the main
  scope and said debug display was off: `sync_contexts` now gives them the context of their
  scope (`Fixed::id`, no values to fix). Tests for both.
