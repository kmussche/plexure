# 09 A Control tab with Scopes, Parameters and Nodes

**Needs plan 08** (the tree of scopes in the session, tabs as leaves, the selected scope).

## Goal
The panel "Inputs & Outputs" becomes **Control**, with three sections in one scrolling
column: **Scopes** (the whole tree of scopes with this UI's tabs as leaves, instead of the
"📑 Scopes" menu and the breadcrumb), **Parameters** (was Inputs) and **Nodes** (was
Outputs). Texts say where a value comes from ("from /Default/tuning") where they now say
"as in the inputs".

Example: the user opens Control, expands Scopes, and sees `Default` with `tuning` and
`fine` below it, `Sweep` beside it, and their tabs as leaves. They click `fine`:
Parameters shows fine's values and Nodes its results. They drag the `spectrum` tab from
`tuning` to `Sweep`, and the tab shows Sweep's values.

## Findings
- The panel is `Tab::Live` (`dock.rs`, `PANELS`, title "Inputs & Outputs"), drawn by
  `live_view::show`: a heading "Inputs" with "↺ Reset" and the "📑 Scopes" menu
  (`scopes::menu`), the breadcrumb (`scopes::breadcrumb`, only while there are scopes),
  the parameters, a separator, a heading "Outputs" with ⚙ (`row_items`) and the toggle
  of parameter nodes, then the nodes. One `ScrollArea` for all, the highlight bar below.
- The scopes menu already draws the tree (`Scopes::tree`, `menu_entries`) with naming of
  a new scope (`Naming`), renaming and "Delete scope".
- User-visible texts naming the inputs: `dock.rs` (panel name and title), `tab_values.rs`
  ("as in the inputs", the hint and hover of the values bar), and the spec (17 places),
  the guide (5), the architecture (1). The command line has none.
- The saved docking layout stores the variant `Tab::Live`, not its title.

## Decisions
- **Names** (maintainer's): Control, Scopes, Parameters, Nodes, in that order in one tab.
- **Sections, not a splitter** (convention of side panels, as the maintainer asked for
  intuitive defaults): each is a collapsible header, open or closed state saved with the
  global state. Their buttons stay at the right of each header (↺ Reset and "+ Scope" on
  Parameters; ⚙ and the parameter-nodes toggle on Nodes). One scroll area as now; in a
  narrow panel rows wrap as they do now.
- **The Scopes section** (plan 08's tree; conventions of file trees):
  - Its header says which scope is selected (`Scopes · /Default/tuning`), so that the
    selection is visible while the section is closed. It is closed at first.
  - Inside are the top-level scopes and their children, with a colour dot each and the
    selected one strong; a click selects. This UI's tabs are leaves with their icon,
    and a click brings the tab to the front.
  - Scopes and tabs are moved by dragging them onto another scope (dropping between
    rows does not reorder: siblings are sorted by name, tabs after scopes).
  - The context menu of a scope has "New scope below", "Rename", "Move to…" and
    "Delete scope", the last disabled with the jobs named when a job uses the scope.
    That of a tab has "Move to…" and "Close".
  - "+ New scope" below the tree makes a top-level scope.
  - The "📑 Scopes" menu and the breadcrumb go.
- **Texts**: where a value is inherited, its scope's path ("from /Default/tuning"; "default"
  for the parameter's own); the spec and guide follow the new names.
- The variant stays `Tab::Live` (only its title changes), so saved layouts keep the panel
  in place; no `SCHEMA_VERSION` bump for this plan.

## Design
- `dock.rs`: `PANELS` and the title: `"{icons::LIVE} Control"` (an icon that fits
  better, e.g. a slider, if `icons.rs` has one).
- `live_view.rs`: `show` draws three `CollapsingHeader`s (ids stable, state in
  `PlexureApp`, saved in the global state, `persist.rs`) with `heading`'s buttons in the
  header row; Parameters and Nodes open at first.
- `scopes.rs`: `tree(app, ui)` for the section from `Snapshot::scopes` and the UI's tab
  leaves (rows, naming a new scope, renaming, deleting, drag and drop with egui's
  `dnd_drag_source`/`dnd_drop_zone`, sending plan 08's actions); `menu` and `breadcrumb`
  removed.
- `tab_values.rs`: the texts above, with the scope a value comes from (the lookup of
  plan 08).
- Tests that look for "Inputs", "Outputs", "scopes" (the menu's accessible label) are
  renamed.

## Tests
`egui_kittest`: the three sections with their names; the tree shows several top-level
scopes, nested scopes and this UI's tabs; a click selects a scope; new, rename and delete
from the tree, delete disabled while a job uses the scope; dragging a scope or a tab
onto another scope sends `MoveScope` or moves the tab; the Scopes header names the
selected scope while closed; open/closed state survives a restart; inherited values say
where they come from. The existing tests renamed.

## Docs
Spec (the panel, "Scopes", "Values per tab"), guide (texts naming the inputs and
outputs), architecture where it names the panel.

## Done
As planned, with these details:

- The sections are `live_view::section` (`CollapsingState::show_header`, the open state in
  `PlexureApp::sections`, `Sections` in the global state with defaults when missing, so no
  `SCHEMA_VERSION` bump). The Scopes header is `📑 Scopes · /path`.
- The tree is `scopes::tree`; drag and drop uses `Response::dnd_set_drag_payload` and
  `dnd_release_payload` on the rows (a `Drag` of a scope or a tab), not `dnd_drop_zone`
  frames, so rows keep their size; a valid target is outlined while hovering. Leaves are
  the open tabs of this UI whose `Fixed::scope` is the scope (`leaves_of`), with
  `tab_values::leaf_title`.
- "Rename" and "New scope below" show a field in the tree (`Editing`, kept in egui's
  temporary data); "+ Scope" in the Parameters header does the latter for the scope shown
  and opens the Scopes section. The old menu entries `menu`, `breadcrumb` and the labels
  "scopes", "switch to" are gone; tests use `open_scopes`/`scope_menu` helpers.
- "default" is shown beside a parameter no scope sets only while there are several scopes.
- Decision record 0032. The e2e tests need no change (they read `data-inputs` and
  `data-outputs`, which are unchanged); the whole of them was run.

## Follow-up: only scopes in the Scopes tree
From the maintainer's testing (2026-12-11): the Scopes section is too busy.

Decisions (maintainer's):
- The tree has **scopes only**, no tabs. This replaces the tab leaves above.
- Scopes are few, so the whole tree is always shown while the section is open; single
  scopes cannot be collapsed.
- Where the tabs (or all values) are listed instead is plan 22, still to be decided.
  Until then a tab is moved with "Move to scope…" in its own menu.
