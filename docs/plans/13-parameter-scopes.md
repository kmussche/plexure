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
