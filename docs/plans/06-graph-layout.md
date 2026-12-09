# 06 A better graph layout: fewer crossings, good places for tables and previews

## Goal
The automatic layout of the graph has few edge crossings. Parameters sit next to the
nodes using them, tables of metadata after their editors, and long edges run through
the gaps between boxes instead of across them. A reload places only what is new, and
everything else stays where it was. "Reset graph layout" runs the algorithm again on
the whole graph. Previews open next to their node without moving anything.

## Decisions
- **An own layered (Sugiyama) layout** (maintainer's decision): left to right, the
  layers of `Graph::layers` as today, long edges split into dummy points, crossings
  reduced by barycentre/median sweeps that respect the order of ports (input rows of a
  box), then coordinates. Pure and deterministic. Turned down: a crate
  (`rust-sugiyama`, `layout-rs`), which would need checking for ports, fixed boxes and
  wasm, and is a dependency to vet for a few hundred lines.
- **Explicit parameters in the layer before their first consumer** (maintainer's
  decision), not all in the first column. Edges are short. A parameter used far apart
  gets a long edge through dummy points. The rules of `Graph::parameter_layer` (after
  the node defining or setting it) still hold. Turned down: the first column, like a
  form (long edges across the graph).
- **Edges go through the dummy points** (maintainer's decision): a long edge is a
  smooth curve through the gaps the layout left for it, never through a box. Turned
  down: one curve from port to port, as now.
- **A reload places only what is new** (maintainer's decision): boxes keep where they
  were, moved or placed by the algorithm earlier. New ones get the place the algorithm
  gives them in the new graph, nudged off overlaps. Turned down: running the
  algorithm again on every reload, keeping only moved boxes.
- **Previews** (maintainer's decisions): opening one places it right of its node in the
  nearest free spot, and nothing else moves. Once there it is dragged on its own. In
  the algorithm (Reset) open previews are vertices like any other, in the layer after
  their node, with an edge from it. A moved preview is not remembered: reopened (or
  after a restart) it is next to its node again. Previews stay unsaved (decision 0022).
- **Tables of metadata** are vertices of the algorithm, in the layer of
  `Graph::table_layer`, with their `Edits`/`Table` edges counted for crossings.
- **"Reset graph layout" resets all** (maintainer's decision): it drops every kept
  place and runs the algorithm on the whole graph. There is no such button yet (found
  while refining plan 07: the only "Reset layout" is the View menu's, which resets the
  docking layout of the tabs). It is a new icon button in the graph's bar
  (`highlight_bar.rs`), next to "Reset view"; the View menu's entry is renamed "Reset
  tab layout" (maintainer's decision). Plan 07 makes the button reset only the
  selection when several boxes are selected.
- Which edges count: for layers, those that order (`EdgeKind` that orders, as
  `Graph::layers` does now). For crossings and dummy points, every edge drawn,
  including `Edits`, `Table`, `DisplayData`, `Feedback` and branches. Their kinds
  decide this in `graph/edges.rs` (a method there if needed, per AGENTS.md: a kind says
  what it means in one place).

## Design
- `plexure-ui/src/layout.rs` becomes a directory (`layout/mod.rs` keeps `Layout`, the
  box sizes and `node_height`), with the algorithm in `layout/sugiyama.rs`. It is pure:
  given vertices with sizes and ports, edges between ports, layers, and boxes
  already placed (fixed), it returns places and the dummy points of each edge. It uses
  only `egui`'s `Pos2`/`Rect`/`Vec2`, so it is tested without a UI.
  1. Layers: nodes by `Graph::layers`. Parameters in the layer before their first
     consumer (at least that of `parameter_layer`). Tables by `table_layer`. Previews
     after their node.
  2. Dummy points for every edge spanning more than one layer, and for edges going back
     (`Feedback`, a table's `Table` edge to its editor): they are routed as long edges.
  3. Crossing reduction: layer-by-layer sweeps (down and up) ordering by the median of
     the neighbours' port positions. A fixed number of sweeps, plus a transpose step,
     keeping the best order seen. Ties broken by graph order, for determinism.
  4. Coordinates: x by layer (column widths as today, `COLUMN_GAP`), y by a priority
     method or Brandes–Köpf with the boxes' heights, ports aligned where possible,
     `ROW_GAP` kept.
  5. With fixed boxes (reload): the algorithm runs on the new graph. Kept boxes stay,
     and each new box goes to its computed place, moved down past any kept box it
     overlaps in its column. Dummy points of edges touching a kept box are recomputed
     around it.
- `Layout` gets `edges: Vec<Vec<Pos2>>` (dummy points per edge, by the edge's index in
  `Graph::edges`), and `graph_view.rs` draws an edge as a spline (Catmull-Rom to cubic
  Béziers, `CubicBezierShape`) through them instead of one Bézier.
- Kept places: `PlexureApp::moved` (`HashMap<BoxIdentity, Pos2>`) becomes `placed`,
  the places of all boxes (computed and moved), by `BoxIdentity`. So a reload keeps
  them and a restart shows what the user saw. Saved like `moved` today
  (`persist.rs`); bump `SCHEMA_VERSION`. `Layout::new(graph, placed)` returns the
  layout and updates `placed` with what it placed. Reset clears `placed`. A new file
  clears it as today.
- Previews (`graph_preview.rs`): the place of an open preview is kept in its preview
  state, not in `placed`. Opening looks for the nearest free spot to the right of
  the node (scanning down, against the layout's rects). Reset gives open previews
  their places from the algorithm.

## Tests
Unit tests of `layout/sugiyama.rs`:
- Crossings counted on the graphs of `examples/*.py` (built in Rust test fixtures, or
  from the graphs the examples check writes) are no more than with the old layout, and
  zero on small trees. Report the numbers in `## Done`.
- Determinism: the same graph twice gives the same layout.
- No box overlaps another. No dummy point lies inside a box.
- A parameter is in the layer before its first consumer.
- Fixed boxes stay, and a new box does not overlap them.

UI (`egui_kittest`):
- A reload that adds a node keeps the others where they were.
- "Reset graph layout" drops kept places; the View menu says "Reset tab layout"
  (`tests.rs` clicks it by that label now).
- Opening a preview moves nothing, and reopening a moved preview puts it next to its
  node again.

## Docs
- Spec "User interface" (graph): the layout, what a reload and Reset do, previews.
- A decision record for the layout (own Sugiyama, parameters before consumers, kept
  places).
- The whitepaper, if it has a figure made by the layout.

## Out of scope
Layout top to bottom; grouping by module or by a user's clusters; animating changes of
place.
