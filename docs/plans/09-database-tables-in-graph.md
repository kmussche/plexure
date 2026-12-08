# 09 Database tables in the graph

**Needs plan 02** (marks in the node header; the 🗄 mark of `persist` nodes).

## Goal

What the database holds becomes visible in the graph:

- **Stored results**: a `persist` node's box gets a last row, `🗄 results ·
  <table name>`, with an output port of its own. `query(node, "history")` edges start
  from that port instead of from the node's result port, so the graph shows that a
  consumer gets what is stored, not the result. Hovering the row gives the table name
  and, if persistence is off, why. Clicking it opens the stored results as a table tab
  (`Target::stored`, as the "Stored" button of the Outputs does).
- **Metadata tables**: each table declared with `@metadata` is a box of its own,
  coloured like the database, with the class name in the header and a row per key
  parameter and field (the shape field marked). Edges go from each node that edits it
  (`@image(annotate=Table)`) into the table, and from the table to each input that
  queries it (`query(Table)`). Clicking the box selects the table and highlights its
  editors and those who query it.

```
[annotated_image] ──edits──▶ [▦ Cell (metadata)] ──▶ [cell_stats ▸ cells]
[measure  ⚡🗄    ]──result──▶ …
[ 🗄 results · m… ]┄┄history┄┄▶ [trend ▸ history]
```

## Decisions

- **Metadata tables are vertices of the graph, in core** (`Vertex::Table(MetadataId)`).
  Today the relation is an edge from each editor straight to each node querying the
  table (`EdgeKind::Table`, made in `edges::declared`). It becomes two edges through
  the table: editor → table (`EdgeKind::Edits`, new) and table → querying input
  (`EdgeKind::Table`). The highlighting (`Graph::related`, `EdgeGroup`s), the
  inspection of pinned edges and `Graph::reach` then work for tables without anything
  of their own, as AGENTS.md asks ("a new relation goes into `EdgeKind`"). Turned
  down: drawing a table box only in the UI from the existing edges. That leaves
  highlighting and edge inspection with direct editor → consumer edges that the
  drawing no longer has.
- **Neither edge orders anything** (as `EdgeKind::Table` today: what edits a table may
  query it), so the topological order and `layers` are unchanged. A table is laid out
  in the column after its last editor, or in the first column if nothing edits it.
  Edges to its consumers may then run leftwards, which is fine for a curve.
- **Stored results stay a row of their node**, not a vertex (maintainer's decision:
  "a distinct attribute row and output port"). Which port an edge starts from is a
  matter of drawing: `EdgeKind::Query(Query::History)` starts at the row.
  `query(node, "annotations")` goes to the metadata table if the node is an editor, as
  that is where the records are. Check how `Query::Annotations` is bound today and
  draw it from the table box when it is about a table.
- `Selection::Table(MetadataId)` joins `Selection::Node`/`Parameter` in the UI.

## Steps

1. **Core**: `Vertex::Table(MetadataId)`, `EdgeKind::Edits` (`carries_result` false,
   `passes` nothing, its own `EdgeGroup` or that of `Table`, `highlighted` like
   `Table`). `edges::declared` makes editor → table and table → input. The index keeps
   edges by both ends for the new vertex, and every exhaustive match over `Vertex`
   and `EdgeKind` gets an arm (the compiler finds them). Check what uses
   `EdgeKind::Table` from an editor (`Graph::table_set`, `table_dependents`,
   `engine.rs` around the `EdgeKind::Query(_) | EdgeKind::Table` arm) and make it go
   through the table, or two steps of `reach`. Update the graph tests that list
   `Table` edges. The whitepaper describes edge kinds: add the table vertex there.
2. **Layout and drawing**: `layout.rs` places table boxes (`Layout::tables`).
   `node_height` gets a row for `persist` nodes. `graph_view.rs` draws table boxes
   (header, rows of keys and fields), the results row with its port, and edges from
   the right ports. `BoxIdentity` gets the kind of box, so that a moved table box keeps
   its place after reloads (`SCHEMA_VERSION` goes up if what is saved changes shape).
   `Selection::Table`, `Highlight` for tables, clicking the results row opens the
   stored table tab, and edge inspection texts (`edge_text`) for `Edits`.

## Tests

- Core: a graph with an editor and two nodes querying the table has editor → table and
  table → input edges and no editor → node edge. `reach` downstream from the editor
  over all kinds finds the two consumers. The topological order and `layers` are as
  before. `table_dependents` (or its replacement) is unchanged in what it returns.
- kittest: the table box is drawn with its name, keys and fields, and clicking it
  highlights the editor and consumers. A `persist` node has the results row, and
  clicking it opens the stored results tab. A history edge starts at the row's port
  (the `Interaction` or the drawn paths say where).

## Docs

- Spec, graph view: table boxes and the results row. AGENTS.md: the concept lines on
  edges and metadata (`EdgeKind::Table` now goes through `Vertex::Table`).
  Whitepaper: the table vertex among the edge kinds. Architecture: one sentence if it
  lists vertices.
- Example: none new. `examples/` already has metadata and `persist` nodes. Check that
  they look right.

## Done

As planned, with these differences:

- `Vertex::Table`, `EdgeKind::Edits` and the table-to-consumer `EdgeKind::Table` are in step 1;
  the whitepaper's table of edge kinds has them. `Graph::related` returns the tables reached
  too (third element) and `ParamOrNode::Table` can start it. `Graph::layers` is unchanged: a
  node querying a table (not one editing it) takes the table's column as before, which is the
  column after its editors, so the table and its consumers share a column and edges from the
  table to them run within it. `Graph::table_layer` places the box.
- `query(node, "annotations")` does not exist (`Query` has only `History`); `query(Table)` is
  `Binding::Table`, drawn from the table.
- The results row says `🗄 results · NODE@VERSION`, not the full table name, which has the
  script's path in it and is known to the session only; hover has the same and why persistence
  is off. The row opens the stored table only where one can be shown (`Snapshot::storing`).
- `BoxIdentity` has a `BoxKind` instead of a bool; `SCHEMA_VERSION` is 36.
- The table box uses the 🗄 icon in its header (the fonts have no better one).
- The examples were not looked at in the UI.
