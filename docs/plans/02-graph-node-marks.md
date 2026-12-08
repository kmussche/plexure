# 02 Marks on the nodes of the graph: what they keep, whether a result is there

## Goal

The header of a node box in the graph shows small marks for what is declared on it,
next to the mark of browser nodes that is there today:

- ⚡ `cache=True`, 🗄 `persist=True`, ✔ `confirm=True`, and the Pyodide mark of
  `browser=True` (exists).

It also shows whether a result for the current values is there, and where it came
from. The ⚡ or 🗄 mark is drawn strong (accent colour) when the result the node has
now came from the cache or the database, and weak otherwise. A node that has a result
of any origin (also computed just now, also without `cache`) gets a small filled dot
at the left of its header; a node without one gets none. Hovering a mark says what it
means: "cache=True: results are kept in memory · the current result came from the
cache".

Example: after changing a parameter back, `spectrum` (`cache=True`) shows a strong ⚡
and a dot: its result came from the cache without running.

## Decisions

- **The values are those the Outputs show**: the root, or the scope chosen in the
  inputs (`live_view::panel_context`), so that the graph and the outputs agree.
- **What counts as "there"**: the node's state in that context is `Done`. Its
  `Origin` (`Computed`, `Cache`, `Database`) says where from. The marks take the same
  view of what a node keeps as the ⚡/🗄 icons of the Outputs rows
  (`live_view::keeping`): none while debug display is on, no 🗄 where persistence is off
  (`Snapshot::storing.disabled`; then drawn crossed out, with the reason on hover).
- **Lazy nodes nobody shows** (`NodeState::Idle`): the engine peeks into its memory
  cache for the node's key in that context, without touching the order of eviction,
  so that the graph shows that showing it would cost nothing. The database is not
  looked up for idle nodes: that is a query to SQLite for every idle `persist` node
  after every change (see Later).
- Marks are drawn, not text in the name. The header keeps the name centred when there
  is room (`graph_view::draw`), and the marks take room from the return type, like
  the browser mark does.

## Design

- `crates/plexure-ui/src/graph_view.rs`: `draw` gets what it needs per node (state
  and origin in the panel context, what it keeps) from the app, not the whole app:
  a `NodeMarks { cache, persist: Option<Result<(), String>>, confirm, browser, result:
  Option<Origin>, cached_idle: bool }` per node, made in the graph tab. Draw the marks
  at the left of the header after the browser mark (the space `mark` is computed
  from), each with a hover text. `live_view::keeping` becomes `pub(crate)` and is
  reused.
- `crates/plexure-core/src/cache.rs`: `Cache::peek(&self, key, dark) -> bool`, without
  the LRU update of `get`.
- `crates/plexure-core/src/engine.rs`: for an `Idle` node with `cache`, whether its key
  in the context is in the cache. Put it into the snapshot in whatever way changes the
  least for those who read states (a field `cached` of `NodeState::Idle`, or a set per
  context next to the states). The browser `Follower` does the same for its own
  engine.
- Icons: `icons::CACHE`, `DATABASE`, `CONFIRM` (exist).

## Tests

- kittest: a graph with a `cache`, a `persist`, a `confirm` and a plain node shows
  ⚡, 🗄 and ✔ on the right ones, each with its hover text (`widget_info`). A `Done`
  node with `Origin::Cache` has the strong ⚡ and the dot, and a waiting node has
  neither. With a scope chosen, the state in the scope's context is used.
- Engine: an idle lazy `cache` node whose key was computed before reports
  `cached`. After Clear it no longer does.

## Docs

- Spec, graph view: the marks and the dot.
- Guide: one sentence where the graph view is described.

## Later

- Looking up the database for idle `persist` nodes (batched, after changes only).

## Done

As planned, with these differences:

- `NodeMarks` is made by `PlexureApp::node_marks` (`tab_values.rs`) and `draw` takes a slice of them.
- The idle-and-cached knowledge is a set (`Snapshot::cached`, `ContextSnapshot::cached`, from
  `Engine::cached`/`cached_in`) rather than a field of `NodeState::Idle`, which keeps every reader of
  states as it was. In the root, lazy nodes with a kept result already show it unasked (`Done` from the
  cache), so the set matters below the root, where only what a context demands is looked up.
- The browser `Follower` does nothing of its own: the web UI shows the server's snapshots, and
  `Follower` engines only compute browser nodes.
- The hover text of the dot says where the result came from; the dot is at the left of the header,
  before the other marks.
