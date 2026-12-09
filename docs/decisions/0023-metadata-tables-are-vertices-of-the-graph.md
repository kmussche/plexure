# 0023 Metadata tables are vertices of the graph; stored results are a row of their node

- Status: accepted
- Date: 2026-12-08
- Commit: feat: tables of metadata are vertices of the graph, edited and queried through edges

## Context
The graph did not show what the database holds: a metadata table was an edge from each
editor straight to each node querying it, and history queries looked like data edges.

## Decision
- A metadata table is a vertex in core (`Vertex::Table(MetadataId)`): an
  `EdgeKind::Edits` edge goes from each editor to it, an `EdgeKind::Table` edge from it
  to each input querying it. Highlighting (`Graph::related`, which also returns the
  tables reached), edge inspection and `Graph::reach` work for tables with nothing of
  their own. Neither edge orders anything, so editors may query their table; the box is
  placed after its last editor (`Graph::table_layer`) and `layers` is unchanged.
- Stored results stay a row of their `persist` node (maintainer's decision), `🗄 results
  · NODE@VERSION`, with a port of its own where `query(node, "history")` edges start;
  clicking it opens the stored table where one can be shown.
- `Selection::Table` selects a table box; moved boxes are told apart by `BoxKind`.

## Alternatives
- Drawing table boxes in the UI only, from the direct edges: highlighting and edge
  inspection would follow edges the drawing no longer has.
