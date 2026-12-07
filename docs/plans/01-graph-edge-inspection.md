# 01 Edge inspection in the graph view

## Goal

Hovering an edge in the graph view highlights it and shows what kind of relation it is,
between what and what. Clicking it keeps that shown until something else is clicked.

## Decisions

- What a kind means for the user is said in `graph/edges.rs` by a new method with an
  exhaustive match (`EdgeKind::describe`), like the other meanings of a kind. The UI
  does not have its own texts per kind.
- No new `Selection` variant for the highlighting of related boxes: an edge is not a
  thing the `Highlight` follows. Its two ends are drawn highlighted while it is
  hovered or pinned, nothing more.

## Design

- `EdgeKind::describe(self) -> (&'static str, &'static str)`: a short name ("data",
  "history query", "argument", "definition", "setter", "branch not in use", …) and one
  sentence of what it does ("`to` waits for `from` and gets its result"). The texts
  follow the doc comments of the variants.
- `graph_view::draw` already computes `from`/`to` points per edge and flattens bezier
  curves for the dashed ones. Keep the flattened points of every edge (one `Vec<Pos2>`
  per edge, in the order of `graph.edges()`), then after drawing:
  - pointer position → nearest edge within 5 px (distance to the polyline segments);
    boxes win over edges (skip when the pointer is over a node or parameter rect);
  - draw that edge again on top, thicker (`accent` stroke);
  - tooltip (`egui::show_tooltip_at_pointer`) with: the name of the kind, `from` →
    `to` (node name, or parameter label, plus the input name for `edge.input`), the
    sentence, and for a `Branch` edge which branch it is.
- A click on an edge sets `pinned_edge: Option<Edge>` in the graph view's state (in
  `PlexureApp`, not saved); a click elsewhere or Escape clears it. A pinned edge is drawn
  like a hovered one and its text shown in a small frame at the bottom left of the
  graph view instead of a tooltip. Return it in `Interaction` (`clicked_edge`) so that
  the app owns the state.
- An `Edge` has no identity across graph versions: clear the pin when the graph
  changes (`graph_version`).

## Changes

- `crates/plexure-core/src/graph/edges.rs`: `EdgeKind::describe`, unit test that every
  kind has a non-empty name (iterate a list of all kinds).
- `crates/plexure-ui/src/graph_view.rs`: polyline per edge, hit test, highlight,
  tooltip, `Interaction::clicked_edge`.
- The caller of `graph_view::draw` in `plexure-ui`: keep `pinned_edge`, clear on graph
  change, draw the info frame.

## Tests

- `egui_kittest` in `plexure-ui` (see existing graph view tests in `tests.rs`): hover
  the middle of a data edge of a two-node graph → the tooltip text contains "data" and
  both node names; click it → the info frame stays after the pointer leaves; click on
  empty space → gone.

## Docs

- Spec, section on the graph view: hover and click on edges.
- Guide: one sentence where the graph view is described.

## Out of scope

- Filtering edges by kind (the highlight bar already chooses `EdgeGroup`s).
- Selecting several edges.

## Done

As planned, with these details:
- `EdgeKind::ALL` was added for the unit test (and any later iteration over kinds).
- The pinned edge is `PlexureApp::pinned_edge: Option<(graph_version, Edge)>`; Escape
  also clears it. `Interaction` has `clicked_edge` and `clicked_elsewhere`.
- The text uses `->` between the ends: the bundled font has no arrow glyph.
- The pointer is taken as in the graph view when it is inside the visible scene
  (`rect_contains_pointer` is false there, the scene's layer is not the one hit).
