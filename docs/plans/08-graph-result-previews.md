# 08 Previews of results in the graph

**Needs plan 02** (the mark of a result in the node's header).

## Goal

In the graph, clicking the result mark in a node's header (plan 02's dot, which
becomes a small 👁 button when the node has a result) opens a small preview next to
the node box. Clicking it again closes it. Several can be open at once, and they move
and zoom with the graph. What a preview shows:

- an image: a thumbnail (at most 200 points on its longest side);
- a plot: its picture, drawn small;
- a data frame or array: `1 204 rows × 7 columns`;
- a plain value: its text as in the Outputs, cut to a few lines;
- a structured value: the summary text of the Outputs;
- while computed again: the previous preview under a spinner. Without a result: what
  the state is ("waiting for frequency", "failed: …").

## Decisions

- **Opened by its own button, not by a click on the box**: a click on the box selects
  the node (highlighting), and opening a preview with every selection would cover the
  graph. The button sits where plan 02 marks that a result is there.
- **The values are those of the Outputs** (`live_view::panel_context`), as for the
  marks of plan 02.
- **Tables only report their shape** (maintainer's decision). It is in the result's
  `TableInfo` already, so no query is needed.
- **Images**: the image query the image tab uses (`ImageQuery`, `index` 0, the whole
  image), scaled down into one texture in the UI. Plots: `ImageQuery::plot` with a
  small fixed size (Agg, about 320×240 pixels, with the dpi chosen so that text stays
  legible), so the worker does not draw a full-size picture for it. Turned down:
  thumbnails made by the worker for images (a new request, for a saving that only
  matters for very large images; see Later).
- **Not saved**: open previews are of this session of the UI, by node name, and close
  when the node is gone after a reload.

## Design

- `crates/plexure-ui/src/graph_view.rs`: the result mark becomes a button
  (`Interaction::preview_toggled: Option<NodeId>`), with hover text "Show a preview of
  the result" or "Hide the preview".
- `crates/plexure-ui/src/graph_preview.rs` (new): `Previews` (in `PlexureApp`: open
  ones by node name, each with its last texture and the run it was made from, and the
  pending query). `show(app, ui, node, rect)` draws a framed box in scene
  coordinates, to the right of the node box, below the header, above the edges. It
  draws over other boxes, with a ✖ to close and the node name. It asks for images and
  plots only when the run changed, and it drops textures of closed previews.
- The graph tab (`dock.rs`/`lib.rs` where `graph_view::draw` is called) toggles
  `Previews` from the interaction and draws the open ones after the nodes.
- The run whose result is shown may be forgotten by the worker when the node is
  computed again (see `value_view::NotThere`): keep the old texture and show the
  spinner, and do not query old runs.

## Tests

- kittest with `Mock`: a node with a data frame result shows the 👁 button. Clicking
  it shows `N rows × M columns`, and clicking again hides it. Two previews are open at
  once. An image node's preview sends one `ImageQuery` and draws a texture no larger
  than 200 points. A plot asks with a fixed small `PlotRender`. A node without a result
  has no button. Previews of a node gone after a reload are closed.

## Docs

- Spec, graph view: previews. Guide: one sentence.

## Later

- Thumbnails made by the worker. Previews of the first rows of a table.

## Done

As planned, with these details:

- `Previews` lives in `PlexureApp::previews`; `PlexureApp::update_previews` works out what is drawn and asks
  for thumbnails before the scene is drawn (it needs the backend), and `graph_preview::draw` only paints in the
  scene. The result mark is now the eye 👁 itself (the dot is gone), and its accessibility label is unchanged.
- Plots are asked for at 320 x 240 pixels with `dpi_percent` 100, and drawn at most 200 points on the longest
  side, like images. Images are never drawn more than 4 times larger than their pixels. Large images are
  thinned (every nth pixel, at most 512 pixels on a side) before they become a texture.
- No example in `examples/`: it is not a feature of the Python API, any node with a result has the eye.
