# 13 Parameter scopes

**Needs plans 09 and 11.**

## Goal

The Inputs & Outputs panel can have named scopes in a tree under the root (the values
everyone sees today). A scope overrides some parameters and inherits the rest from its
parent. The user switches the panel between scopes; outputs opened from a scope show
its values. This is like tabs with fixed values (plan 11), but named, shared by several
tabs, and nested.

## Decisions

- A scope is a named context (plan 09): `{ id, name, parent, values }`, where `values`
  are only what the scope sets itself; the rest is inherited through the engine's
  context tree. The scope tree is the context tree, one to one, so nothing is merged in
  the UI.
- A tab with fixed values (plan 11) is an unnamed child of the scope it was opened from.
- Only scopes with something open (a tab, or the panel showing it), and their
  ancestors, are sent as contexts; others are kept as data. Nodes in a scope are
  computed for what is demanded there only.
- Scopes are per file, kept across restarts (saved state, by parameter identity), and
  per client on the web (as contexts are).
- What the user does in a scope acts in it: setting a value sets it in the scope;
  Recompute, Confirm, row selection and setters carry the scope's context. Metadata
  editing and debug display stay root-only (v1), as in plan 11.
- Inherited values are shown in a weak style with "from <scope>", not grayed out: gray
  means "not in use" (plan 07, inactive branches).

## Design

- UI model (`crates/plexure-ui`): `Scopes { scopes: Vec<Scope>, current: Option<ScopeId> }`
  in the per-file state of `PlexureApp`; views get `scope: Option<ScopeId>` (and plan
  11's tab scope); `Target` keys tabs by `(Target, instance)` as in plan 11.
- Inputs panel (`live_view.rs`):
  - above the parameters: a breadcrumb `root › tuning › fine` with a menu to switch,
    add a child scope, rename, delete (deleting a scope with children moves them up);
  - in a scope, every parameter row shows whether it is inherited (weak, with the value
    and where it comes from) or set here (normal, with a "↺" that sends
    `UnsetParameter` to inherit again); editing an inherited value sets it here;
  - the outputs list of a scope shows the node states of the scope's context
    (`Snapshot::contexts[id].nodes`, already resolved, shared instances included).
- Contexts: `PlexureApp` derives the set of contexts it needs from the open scopes and
  tabs each frame and sends `SetContext`/`DropContext` for the differences only.
- CLI: `plexure set --scope NAME p=v`, `plexure show --scope NAME NODE` need scopes in
  the session rather than the UI. v1: scopes stay a UI thing and the CLI keeps
  `--with` (plan 09); moving scopes into the session is a later step if wanted.
- Saved state (`persist.rs`, `saved.rs`): scopes, current scope, views' scopes; bump
  `SCHEMA_VERSION`.

## Tests

- kittest: create a scope, override a value → `SetContext` with that override; a child
  scope inherits and overrides another; "↺" removes the override; deleting a parent
  moves children up; switching scope shows the scope's outputs states from the mock
  snapshot.
- Unit tests of the UI's scope tree: a scope sends only its own values; deleting a
  parent moves its children up with their own values unchanged.
- Saved state round trip.

## Docs

- Guide: "Scopes"; spec: scopes, and how they relate to tab values and contexts.

## Out of scope

- Scopes in the CLI and the session (see above); comparing scopes side by side in one
  view.

## Done

Built in `crates/plexure-ui/src/scopes.rs` (`Scopes`, `Scope`, the menu and the
breadcrumb), with `tab_values.rs` making the contexts. What differs:

- **Ids and model**: a scope is `{ id, name, parent, values }` with `values` by parameter
  identity (label, type) like fixed values of tabs, and a context id given while it needs
  one (not saved; contexts are made again from the values). The tab's scope is
  `Fixed::scope` (saved), not a field of the views; `Fixed::context()` is the tab's own
  context, else its scope's. `SCHEMA_VERSION` 31.
- **No `UnsetParameter`**: "↺" and setting a value change the scope's values, and
  `sync_contexts` sends `SetContext` with the new values (which replaces them), as tab
  values do since plan 11. "↺ Reset" in a scope has it set nothing.
- **What a scope computes**: the scope shown demands what the root computes (every node
  but lazy ones and those only branches take, `Graph::on_demand` of the root's graph)
  plus its tabs' nodes, so that its outputs have values; a scope with open tabs only
  demands their nodes. Lazy nodes are computed there by their tab or "▶".
- **Deleting** moves child scopes and the tabs opened from the scope up to its parent
  (tabs are unnamed children, so they move like the scopes; their own values stay).
  As the session drops the contexts below a dropped one, `sync_contexts` forgets what
  it told about them and makes those still needed again (`below`).
- **Menu**: "📑 Scopes" beside "↺ Reset" (switch, "+ New scope below …", name, delete);
  "+ New scope" asks for the name first (a field with the focus, `scope N` if left
  empty, no name taken twice) and makes the scope with "Create" or Enter;
  the breadcrumb `root › …` is only shown while there are scopes, so the root looks as
  before but for that button. Tab titles: `curves · tuning [frequency=2]`.
- **Tabs per scope**: the outputs' buttons open the lowest-numbered tab of the node
  opened from the scope shown, else a new instance (`PlexureApp::in_scope`). Plugin
  tabs (GStreamer, ImGui) stay of the root.
- Debug display: the outputs of a scope disable the 🐞 button with a hover text and do
  not show the displays under the rows. Metadata editing is disabled in tabs of a scope
  by the existing check of plan 11 (its hover text now names scopes too).
- Tests: unit tests of the tree in `scopes.rs`; kittests
  `a_scope_sets_values_of_its_own_and_takes_the_others_from_above`,
  `a_new_scope_is_named_before_it_is_made`,
  `a_tab_opened_from_a_scope_shows_its_values`,
  `deleting_a_scope_moves_what_was_below_it_up`,
  `scopes_are_kept_and_made_again_parents_first_after_a_restart`,
  `debug_display_is_of_the_root_only`.
- Docs: spec "Scopes" (user interface), "Keeping state", "Contexts"; guide "Scopes";
  architecture; `AGENTS.md`; the docstring of `examples/plots.py`.
