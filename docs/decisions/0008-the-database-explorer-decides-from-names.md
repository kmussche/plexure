# 0008 The database explorer decides from names and bookkeeping only

- Status: accepted
- Date: 2026-12-07
- Commit: feat: database explorer, a panel and `plexure database` listing and cleaning up the database of results

## Context
The database of results gathers tables of old versions, of scripts no longer there,
metadata with drafts and archived copies. A panel and `plexure database` were to list
and clean them up, without risking what users entered.

## Decision
- Rust alone reads and changes the database, as everywhere else. What a table is, and
  what may be done to it, is decided in `database/inventory.rs` (pure) from its name
  and the bookkeeping tables, never guessed from its columns; tables something else made
  are `Other` and left alone.
- Result tables not in use may be deleted, with their files (only what `parts_in`
  allows for the table's folder). The table the graph shown uses is cleared with Clear
  (0002). Metadata tables are only archived or migrated; an archived copy may be deleted.
  A table that another file kept by the session uses is not changed.
- Changes go through the query (`DatabaseQuery::change`), not through actions: actions
  are answered by a snapshot only, and on the web a query after an action may overtake
  it, while the panel needs the outcome and the list after the change.
- Web clients who may not change the root may not change the database (it may hold
  other scripts' tables).

## Consequences
New kinds of tables need a name the inventory can classify. Sizes are those of the
tables' folders, not SQLite's own per table (`dbstat` may be missing). Browsing the rows
of any table and `VACUUM` were left for later.
