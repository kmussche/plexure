# 0029 The graph is laid out in layers; the place of every box is kept

- Status: accepted
- Date: 2026-12-10
- Commit: feat: a layered layout of the graph with few crossings, kept places and Reset graph layout

## Context
The layout put one stack of boxes in each column, in the order of the graph, so edges
crossed freely and ran across boxes, every explicit parameter was in the first column with
long edges to its nodes, a table of metadata was in the same column as the nodes which query
it, and a preview was drawn over whatever was next to its node. Only boxes the user moved were
remembered, so a reload could move the others.

## Decision
- **An own layered (Sugiyama) layout**, `plexure-ui/src/layout/sugiyama.rs`: pure, with only
  `egui`'s geometry types, so it is tested without a UI. Long edges become chains of
  dummy points, one per layer in between; an edge going back (a table to the editor
  which also queries it, feedback, an edge inside a layer) has a point in every layer from its
  end to its start and runs round the boxes. The order in layers comes from sweeps down and up
  (barycentre of the ports of the neighbours, not just their order) with swaps of neighbours,
  the best order seen kept. Coordinates come from sweeps which solve, per layer, the nearest
  places to what the links want that keep the order and the room (isotonic regression), with
  weights which straighten chains of points. Ties are decided by the order of the graph:
  the result is deterministic.
- **Layers are the graph's, with two changes** (`layout::layers`): a table is before the nodes
  which query it unless that makes a cycle (an editor which queries its table), and an
  explicit parameter is in the layer before its first consumer, not the first column. The
  layering is the layout's, not `Graph::layers`, which is unchanged.
- **Every edge drawn counts for crossings** and gets points; only those which order decide
  layers. The ends of an edge (rows of inputs, the row of stored results) are ports, shared by
  drawing and layout (`Layout::ends`).
- **The place of every box is kept** (`PlexureApp::placed`, saved per file, replaces `moved`):
  boxes which have a place stay, the algorithm runs on the whole graph and the kept boxes are
  fixed in it, so that new boxes and the points of edges are put around them and moved down past
  what they would overlap. This is also what lets a part of the graph be laid out again
  (`Layout::new` with some places removed). A box which is dragged re-runs its edges through
  the gaps evenly (`Layout::reroute`) instead of laying everything out again.
- **"Reset graph layout"** (a button in the bar of the graph) clears the places and runs it all
  again; the View menu's entry which resets the docking layout of the tabs is "Reset tab layout".
- **Previews** are put next to their node when opened, in the nearest free place (both ways
  from the header), and then dragged on their own; the place is not kept. Only Reset has them
  in the algorithm, as boxes (`layout::Extra`) in the layer after their node.

## Alternatives
- A crate (`rust-sugiyama`, `layout-rs`): ports, fixed boxes and wasm would need checking, and
  it is a dependency to vet for a few hundred lines.
- Parameters in the first column, like a form: long edges across the graph.
- One curve from port to port: it runs across boxes in between.
- Running the algorithm again on every reload, keeping only moved boxes: it moves what the
  user did not touch.
- Scanning only downwards for the place of a preview: the nearest place also above is
  never farther and keeps the preview near its node.

## Consequences
- Anything saved of the layout changed shape (`SCHEMA_VERSION` 42): `placed` has all boxes.
- Places of boxes which are no longer in the graph stay in `placed` until the file is forgotten.
- The test fixtures (`layout/fixtures/*.json`) are the graphs of the examples, written by
  `scripts/layout-fixtures.py`; the crossings they have are compared with the old layout.
