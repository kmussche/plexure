# 07 Graph editing: lock, multi-select, drag together

**Needs plan 06** (kept places, "Reset graph layout", the places of previews).

## Goal
- A lock which switches moving boxes off, so that a stray drag pans the view instead of
  moving a box.
- Select several boxes (Shift/Ctrl+click, Shift+drag for a rubber band) and drag them
  together.
- Lay out again only the selected boxes, everything else staying where it is.

Example: the user Shift+drags a rectangle around three parameters and the node using
them, drags the group down to an empty area, and then, unhappy with the order inside,
picks "Reset layout of selected" in the right-click menu. Then they lock the graph with
the 🔒 button so that panning around never moves anything again.

## Findings
- The selection is one `Option<Selection>` (`PlexureApp::selection`, `highlight.rs`),
  toggled by a plain click (`toggle_selection`, `lib.rs`); clicking empty space
  unselects nothing (`GraphInteraction::clicked_elsewhere` only unpins an edge). It is
  saved per file as `(BoxKind, String)` (`persist.rs`, `selection_identity`,
  `find_selection`).
- Boxes are dragged one at a time: `draggable_box` (`graph_view.rs`) senses
  `click_and_drag`, and `GraphInteraction::dragged` (`Dragged::Node|Parameter|Table`)
  is applied in `PlexureApp::moved_box` (`lib.rs`), which keeps the place in `moved`
  (`placed` after plan 06).
- A drag on empty space pans the `egui::Scene` (`lib.rs`, `show_graph`). egui 0.37's
  `Scene::drag_pan_buttons(DragPanButtons)` chooses which buttons pan, so a drag can be
  kept from panning.
- Boxes have no right-click menu.
- The only "Reset layout" today is in the View menu and resets the docking layout of
  the tabs; the graph has no reset of its layout yet. Plan 06 adds it as "Reset graph
  layout" (corrected there).
- The graph's bar (`highlight_bar.rs`, at the bottom of the graph tab) has the
  highlight toggle, its settings and "Reset view".

## Decisions
- **Behave as people expect from graph and diagram editors** (maintainer's decision, the
  rule over every detail below): selecting several boxes works the way it does in common
  editors (draw.io, Figma, node editors). The details below are that convention applied
  here. Where they leave something open, the implementer follows the convention, not
  their own idea. The one place where Plexure differs is the rubber band, because a
  plain drag pans here (see below).
- **One selection, a set with a primary** (maintainer's decision): `Selection` stays the
  kind of one box; the selection becomes a set of them with a primary, the last one
  clicked. All are drawn selected and move together. Highlighting of related boxes, the
  Outputs and the other views follow the primary only, as they follow the one selection
  now. Turned down: a second selection only for moving (two outlines, confusing), and
  highlighting the union of all selected.
- **Clicks** (maintainer's decisions): Shift or Ctrl (Cmd on macOS) + click adds a box
  (it becomes the primary) or removes it. A plain click makes the box the only one
  selected; on the only selected box it unselects it, as now. A click on empty space
  unselects all. Ctrl+A (Cmd+A) selects every box and Escape unselects all, while the
  graph has the focus (as usual in editors; asked at first, then made part of the rule
  above).
- **Rubber band by Shift+drag on empty space** (maintainer's decision): it adds what its
  rectangle touches (nodes, parameters, tables) to the selection; a plain drag still
  pans. Turned down: the secondary button (right-click opens menus), a plain drag with
  panning moved to another button.
- **The lock stops moving boxes, and only that** (maintainer's decision): while it is
  on, a drag on a box pans the view like a drag on empty space. Selecting, the rubber
  band, opening and closing previews and both resets keep working: a reset is an
  explicit command. Turned down: also stopping the resets, the previews' toggles, or
  the dragging of previews.
- **The lock is a global, saved icon button, off at first** (maintainer's decisions): 🔒
  / 🔓 in the graph's bar, next to "Reset view" and "Reset graph layout"; one lock for
  every file, in the global saved state.
- **Previews follow their node** (maintainer's decision): they are not selectable; when
  a node moves (alone or in a group), its open preview moves by the same offset. They
  can still be dragged on their own (plan 06). Turned down: previews in the selection;
  previews staying put when their node moves.
- **Reset of the selection** (maintainer's decisions): in a new right-click menu of
  boxes, which has only layout entries for now ("Reset layout of selected"; the node's
  actions stay in the "…" menu of Outputs). Right-clicking a box which is not selected
  selects it alone first. The toolbar's "Reset graph layout" resets only the selection
  when two or more boxes are selected, and says so in its tooltip ("Reset layout of
  selected"); with one or none it resets all. Turned down: a dropdown with both; the
  toolbar always resetting all.
- **The whole selection is saved** (maintainer's decision), per file, with its primary.
- **Names** (maintainer's decision, with plan 06): the graph's button is "Reset graph
  layout", the View menu's "Reset tab layout".

## Design
- `highlight.rs`: `GraphSelection { boxes: Vec<Selection>, primary: Option<Selection> }`
  (in order of selection; `primary` is in `boxes`) with `only`, `toggle` (add or remove;
  the primary becomes the last remaining), `extend` (band), `clear`, `contains`,
  `primary()`. `PlexureApp::selection` becomes this; what read the one selection now
  reads `primary()` (highlighting, `live_view.rs`, the views), so their behaviour does
  not change. `Highlight` marks every selected box `Relation::Selected`, relations only
  from the primary.
- `graph_view.rs`: `GraphInteraction::clicked` carries the modifiers (`Modifiers::command`
  or `shift`); `lib.rs` maps a click to `only`/`toggle`, and `clicked_elsewhere` to
  `clear`. `draggable_box` takes `locked`: then it senses `click` only, so that the drag
  reaches the scene and pans. A drag of a selected box moves every selected box by its
  delta (`Dragged` stays one box and a delta; `moved_box` applies the delta to all of
  the selection when the dragged one is in it, and keeps each place); a drag of an
  unselected box selects it alone and moves it, as in other editors (with Shift/Ctrl
  held it is added first and the whole selection moves). Ctrl+A and Escape are read
  while the pointer is over the graph or it has the focus, not while a text field has
  it.
- Rubber band (`graph_view.rs`): when a primary drag starts on empty space with Shift
  held, `show_graph` sets `Scene::drag_pan_buttons` without `PRIMARY` for as long as
  that drag lasts (kept in `PlexureApp`, `banding: Option<Pos2>`), the band is drawn as
  a translucent rectangle, and its release `extend`s the selection by the boxes whose
  rects (`Layout`) it touches.
- Previews (`graph_preview.rs`): moving a node also moves the place of its open preview
  by the delta.
- Context menu (`graph_view.rs`): `Response::context_menu` on boxes, one entry "Reset
  layout of selected"; the request goes back in `GraphInteraction`.
- Reset of the selection (`lib.rs`, with plan 06's `layout/`): remove the selected boxes
  from `placed` and lay out again; the algorithm keeps every other box fixed and gives
  the removed ones places, nudged off overlaps (as for new boxes on reload). Open
  previews of selected nodes go next to their node again.
- Lock: `PlexureApp::graph_locked: bool`, a button in `highlight_bar.rs` (icon in
  `icons.rs`, accessible label "Lock layout" / "Unlock layout", tooltip saying what it
  stops), saved in the global state (`persist.rs`, like `row_items`).
- Saving (`persist.rs`): `File::selection` becomes `selection: Vec<(BoxKind, String)>`
  and `primary: Option<(BoxKind, String)>`; boxes no longer in the graph are dropped on
  restore. Bump `SCHEMA_VERSION` (`plexure-core/src/saved.rs`).

## Tests
`egui_kittest` (`plexure-ui/src/tests.rs`):
- Shift+click and Ctrl+click add and remove; a plain click selects one box only; a
  click on empty space, and Escape, clear; Ctrl+A selects all (not while typing in a
  field); the views (Outputs) follow the primary.
- Shift+drag on empty space selects what the band touches (a node, a parameter, a
  table) and does not pan; a plain drag pans.
- Dragging a selected box moves all selected by the same offset, also tables and
  parameters, and an open preview of a moved node with them; dragging an unselected box
  selects it alone and moves it.
- With the lock on, dragging a box pans the view and moves no box; selecting and the
  resets still work; the lock is saved globally and off at first.
- "Reset layout of selected" (menu and toolbar with two or more selected) moves only the
  selected; with one selected the toolbar resets all.
- The selection and primary survive a restart (`persist.rs` round trip).

## Docs
- Spec "User interface" (graph): selecting several boxes, the band, dragging together,
  the lock, the resets.
- Guide, where the graph is described: the gestures in a few lines.

## Out of scope
Selecting previews; aligning or distributing selected boxes; undo of
moves.

## Done
Built as planned, with these differences:
- `Dragged` is a struct (`what: Selection`, `delta`) instead of one variant per kind; the interaction also carries
  the keys held (`Interaction::modifiers`), the box whose menu was opened (`menu_opened`) and
  `reset_selected`. A click on empty space is the scene's own response being clicked (not `clicked_elsewhere`, which
  is also set by a click on a box and only unpins an edge). The preview's drag area senses clicks too, so that a click
  on a preview is not a click on empty space.
- The toolbar button's accessible label is "Reset layout of selected" while two or more boxes are selected (the plan
  only had the tooltip say so).
- Right-clicking the row of an implicit parameter opens no menu (the row senses clicks above its box); the header and the
  rest of the box do. Rows can be selected and are in the set, but they have no box to move.
- Ctrl+A and Escape are read while the pointer is over the graph (the graph has no focus of its own), not while text is edited.
- `SCHEMA_VERSION` is 43. Decision 0030. `GraphSelection::primary()` is what plan 15 needs; the selected boxes are `boxes()`.
