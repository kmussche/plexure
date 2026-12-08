# 11 Parameter values per tab

**Needs plan 09.**

## Goal

An image, plot, table or value tab can fix some parameter values for itself, instead of
following the values set in the inputs. The same node can be open in several tabs with
different values side by side (for example the same plot for two `method`s).

## Decisions

- A tab with fixed values is shown from a context of its own (plan 09): a child of the
  context the tab was opened from (the root; a scope once plan 13 is there) whose values
  are the fixed ones. Tabs without fixed values show their parent context as today.
- Only parameters in the node's parameter set in that context can be fixed. A fixed
  value is text like an entry in the inputs and is checked the same way
  (`check_entry`), with the limits of that context.
- "Duplicate tab" makes a second tab of the same target; tabs of one target are told
  apart by an instance number. A duplicate starts with the values of the original
  fixed, so that it is ready to be changed.
- Fixed values are kept per file across restarts, keyed by parameter identity (like
  saved values, `selection_identity` in `persist.rs`); a value which no longer fits is
  dropped with a warning in the tab.
- What the user does in the tab acts in its context (plan 09): Recompute, Confirm,
  selecting a row (`@select`), setters of interactive plots. A row selected in such a tab
  sets the selected parameters as fixed values of the tab. Metadata editing and debug
  display stay root-only (disabled in the tab, with a hover text saying why).

## Design

- UI model (`crates/plexure-ui/src/value_view.rs`, `Target`): add `instance: u32`
  (0 = the tab there is today). Views (`TableView`, `ImageView`, `ValueView`) get
  `fixed: BTreeMap<SavedKey, Option<String>>` where `SavedKey` is the identity used for
  saved parameter values. The dock (`dock.rs`, `sync_dock`) keys tabs by
  `(Target, instance)`.
- Each view with `fixed` non-empty owns a `ContextId` (allocated by the app, stable
  while the tab is open). `PlexureApp` sends `UiAction::SetContext { id, parent, values }`
  when the fixed values change and `DropContext` when the tab closes or the values are
  cleared; the tab's demand, Recompute, Confirm and row selection carry its context.
- Reading the result: the node's state as `Snapshot::contexts[id].nodes` has it (it is
  resolved there, shared instances included). Pages, images and frames are asked for by
  run id as today.
- Tab bar: a "📌 Values" button opens a popover listing the node's parameters (in that
  context) with checkboxes "fixed" and an editor per fixed one (reuse the editors of the
  inputs panel, `live_view.rs`). The tab title gets the fixed values:
  `curves [frequency=2]`.
- "Duplicate tab" in the tab's context menu (`dock.rs`).
- Saved state (`persist.rs`, `saved.rs`): views carry `instance` and `fixed`; bump
  `SCHEMA_VERSION`. On restore, contexts are set again after the graph is known.

## Tests

- kittest with the `Mock`: fixing a value sends `SetContext` with the value; closing the
  tab sends `DropContext`; a duplicate tab has its own instance and fixed values; the
  tab shows the state from its context's snapshot; a row selected in the tab sends
  `SelectRow` with the tab's context.
- Saved state round trip with `fixed` and `instance`.

## Docs

- Guide: "Values per tab"; spec: tabs and contexts.
- Example: mention in the docstring of `examples/plots.py` that a duplicated tab can fix
  `frequency`.

## Out of scope

- Named, shared sets of values (plan 13).
- Metadata editing and debug display in tabs with fixed values.

## Done

Mostly as planned (`crates/plexure-ui/src/tab_values.rs`). What differs:
- Contexts are not sent on events (fixing, closing, restoring) but worked out every
  frame: `PlexureApp::sync_contexts` compares what the open tabs need with what it told
  the session and sends only the differences (`DropContext`, `SetContext` parents first,
  `Demand` there). Closing, reloads, restarts and reconnections so need no code of their
  own; ids are not kept across restarts (the session has none then), only the values.
- The web page posts actions about contexts other than the root one after the other
  (`UiAction::in_context`, `InOrder` in `plexure-web`), as posts are concurrent and the
  server needs a context before what is done in it.
- Fixed values are keyed by parameter identity, label and type (`(String, String)`),
  not `SavedKey`. Value tabs are `Tab::Value((node, instance))`; tables and images use
  `Target::instance`.
- The editor is not a popover: "📌 Values" toggles a grid under the tab's bar, which
  stays open while values are changed and is simple to test. It lists the parameters of the node over
  all branches (`Graph::all_branches`), plus those fixed already, so that a branch not
  chosen yet can be fixed too. Recompute, Confirm and Run are in that bar, not only in
  the menu, as the outputs list acts on the root.
- "Duplicate tab" is also a button (🗐) in the bar. The duplicate opens with the editor
  shown.
- A row selected in a tab becomes fixed values through the context's snapshot
  (`adopt_context_values`: values the session changed, other than those the UI told).
- Setters of interactive plots act in the tab's context: `InteractQuery::context`
  (left out of the JSON for the root), mapped by `Session::query_for(client, …)`
  (`POST /query?client=`), applied with `Engine::set_by_plot_in`.
- Not in a tab with values: the mark of the selected row (`ContextSnapshot` has no
  selection) and the progress/confirm text over a plot being updated, which still reads
  the root. Debug display is shown as a disabled 🐞 with a hover text in the bar.
- Closing a duplicate (instance > 0) forgets it; the first tab keeps its values.

For plan 13: `Wanted::parent` is always the root here; a scope only has to give the
tab its parent context id (and `parents_first` already orders nested ones).
