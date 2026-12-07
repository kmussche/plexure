# 08 Database explorer

## Goal

A "Database" panel which lists everything in the database of results of the shown file:
tables of `persist` nodes (also of old versions and of scripts no longer there),
metadata tables (with their drafts, archived copies) and the recent values, with rows,
size on disk and whether the current graph uses them; and which cleans up: delete a
table with its files, migrate or archive a metadata table. The same as a command:
`plexure database`.

## Decisions

- Read and changed by Rust only (`results_db.rs`), never the worker, like everything
  else in the database.
- What a table is, is decided in `database.rs` (pure) from its name and the bookkeeping
  tables: result tables are named `script@node@version` (`database::table`), metadata
  tables have `plexure_metadata`. Nothing is guessed from the column layout.
- Deleting:
  - a result table of an old version, or of another script: allowed, with a
    confirmation showing rows and bytes;
  - the result table the shown graph uses: that is Clear (plan 02 / `clear_results`),
    offered there instead;
  - a metadata table (what users entered): only "archive" and "migrate" (existing
    `Results::archive_table`/`migrate_table`); deleting an archived copy is confirmed
    like any other table (maintainer's choice: names are too long to type);
  - in the web UI only for clients with `RootAccess` (like changing the root), as the
    database may hold other scripts' tables.
- Browsing the rows of a table not used by the graph is a second step (see "Later").

## Design

- `crates/plexure-core/src/database.rs`:
  - `pub struct Inventory { pub tables: Vec<TableEntry>, pub path: PathBuf, pub bytes: u64 }`
  - `pub struct TableEntry { name, kind: TableKind, script: Option<String>, node:
    Option<String>, version: Option<String>, rows: u64, bytes: Option<u64>, usage: Usage }`
  - `TableKind::{Results, Metadata, Drafts, Archived, Recent, Internal}`,
    `Usage::{Current, OtherVersion, OtherScript, Unused}`, decided by a pure
    `classify(name, bookkeeping, graph, script) -> (TableKind, Usage, …)` from the
    decoded name parts and the shown `Graph`'s tables.
- `crates/plexure-cli/src/results_db.rs`:
  - `SqliteResults::inventory()`: `sqlite_master` for the tables, `count(*)` each,
    the folder sizes of result tables with files (walk the data storage folder of the
    table; `database.rs` says which folder), the file size of the database.
  - `SqliteResults::drop_results_table(name)`: refuses anything but a result table;
    reads the file paths of its rows (allowed paths only, as `replace` of plan 02),
    drops the table and its `plexure_tables` row in one transaction, removes the files
    after commit.
- Frontend (`crates/plexure-core/src/frontend.rs`): `UiQuery::Database` →
  `UiReply::Database(Result<Inventory, String>)`; `UiAction::DropTable { name }`,
  `UiAction::ArchiveTable { table }` / `MigrateTable` (reuse what `plexure metadata`
  calls through the engine: `Engine::migrate_metadata`). Arms in `Session::query` /
  `Session::apply`, the web server (refuse for clients without `RootAccess`), the test
  `Mock`.
- UI: `crates/plexure-ui/src/database_view.rs`, a panel like the Runs tab
  (`runs_view.rs`): a table grouped by kind, columns name/node/version/rows/size/usage;
  per row the actions allowed; a confirmation dialog; asks `UiQuery::Database` when
  opened and after an action (not periodically).
- CLI: `plexure database [FILE]` prints the inventory (render in `command.rs`, like the
  other reports); `plexure database drop TABLE` deletes a result table not in use.

## Tests

- `database.rs`: `classify` for current, old version, other script, metadata, drafts,
  archived, recent.
- `results_db.rs`: inventory of a database with two versions of a node, sizes counted;
  `drop_results_table` removes rows, bookkeeping and files, refuses a metadata table.
- Session or web test: `DropTable` refused for a client without root access.
- kittest: panel lists a fake inventory from the `Mock`, the delete button opens the
  confirmation.

## Docs

- Spec: new section "Database explorer"; guide: a paragraph and the command.

## Later

- Browsing the rows of any table (a `PageQuery` for a table by name, answered by
  `results_db` like `stored_page`), and opening them in a table tab.
- Vacuum after deleting (`VACUUM` blocks the database; maybe a button).

## Done

As planned, with these differences in detail:

- Changes go through the query, not through actions: `UiQuery::Database(DatabaseQuery {
  change: Option<TableChange> })` is answered with `DatabaseReply { inventory, outcome }`.
  Actions are answered by a snapshot and nothing else (errors are only printed), and in the
  web UI a query sent after an action may overtake it; the panel needs the outcome ("deleted
  …" or why not) and the list after the change. `TableChange { action: Drop | Archive |
  Migrate, table }` stands for `DropTable`/`ArchiveTable`/`MigrateTable`.
- Root access: the web server passes `confined` (no `RootAccess`) to `Session::query` as for
  `Paths`; `Session::database` then refuses any change and says `may_change: false` in the
  inventory, so the panel disables its buttons. Tested through the router
  (`the_database_is_only_changed_by_whom_may_change_the_root`, also that the table in use
  is refused from a local client).
- `TableKind::Other` was added for tables something else made (left alone, never changed).
  The pure parts are in `database/inventory.rs` (`classify` returns a `TableEntry` without
  rows and size; `Shown::of(graph, script)` has the tables a graph uses; `check` says why an
  action is refused). Table names are made by `database::table_name` and
  `annotations::table_name`, so that `Shown` needs no full `Table`; `folder_of(name)` gives
  the folder of the data storage from the name.
- Archive works for metadata tables the file shown does not use too
  (`SqliteResults::archive_unused`), so that they can be deleted (once archived); those of the file go through `Engine::archive_metadata`/`migrate_metadata`.
  Migrate is offered for the file's tables only (it says "nothing to do" when they fit).
- Besides "in use" by the graph shown, a table which another file kept by the session (a
  parked one of the same database) uses is not deleted or archived.
- `drop_table` handles both result tables (bookkeeping row and files, only what
  `parts_in` allows for the table's folder, tested with rows naming another folder and a
  file outside the data storage) and archived copies; refusals happen inside its
  transaction.
- The command is `plexure database [--script FILE] [drop TABLE]`, as the other commands name
  the file with `--script`. Archive and migrate stay `plexure metadata`.
- The bytes of a table are those of its folder in the data storage (`None` without one);
  SQLite's own size per table is not counted (`dbstat` may not be compiled in). The
  inventory has the size of the database file with its write-ahead log.
- The panel asks when it becomes visible (not drawn in the frame before), after a new
  graph, after a change and with its 🔄 button.
- `SCHEMA_VERSION` 28, for the new `Tab::Database` in the saved layout.
- The panel is a tab of the main area, beside the graph (maintainer's choice), not of the
  bottom area with Runs and Logging.
