# 0022 Previews in the graph are opened by their own button

- Status: accepted
- Date: 2026-12-08
- Commit: feat: previews of results in the graph, opened by the eye of a node

## Context
Users wanted to glance at results in the graph without opening tabs.

## Decision
- The eye 👁 in a node's header (0016) opens and closes a preview next to the box;
  clicking the box still only selects. Several may be open; they move and zoom with the
  graph. Not saved: open by node name for this UI, closed when the node is gone.
- The values are those of the Outputs, as for the marks.
- Tables only report their shape, from `TableInfo` (maintainer's decision). Images use
  the image tab's `ImageQuery`, thinned in the UI; plots ask `ImageQuery::plot` at
  320 × 240 pixels so the worker draws nothing large. Previews are at most 200 points.

## Alternatives
- Opening a preview with each selection: it would cover the graph.
- Thumbnails made by the worker: a new request, for a saving that matters only for very
  large images.
