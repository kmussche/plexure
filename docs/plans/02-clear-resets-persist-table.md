# 02 Clear starts a new table after a version error

## Goal

When the table of a `persist` node no longer fits the graph ("its table in the database
has other columns" or "what is upstream of it changed … (another fingerprint): change
the version of the node"), the user can press Clear on that node instead of having to
change `version`. Clear removes the old rows and their files, makes the table again for
the graph as it is, and the node stores results again.

## Decisions

- Only for result tables of `persist` nodes. Metadata tables keep their rule: never
  changed or dropped but by `plexure metadata migrate|archive`.
- Clear on such a node drops the whole table of that version (that is what Clear means
  anyway: all stored results of the node), so the confirmation says how many rows go.
- The error message says both ways out: "change the version of the node, or clear its
  stored results".

## Design

Today `results_db::open` calls `SqliteResults::prepare(&table)` per node; an `Err`
becomes the node's entry in `Database::tables` and the node keeps nothing
(`Stored::disabled`, shown in the outputs by `live_view.rs`, where Clear is then
disabled because `database` is false).

1. `database.rs`: the reason a table cannot be used gets a kind:
   `Database::mismatched: BTreeMap<NodeId, Table>`: the table as the graph wants it, for
   the nodes whose `prepare` failed because of other columns or another fingerprint
   (not for other errors: no version, unsupported type, database cannot be opened).
   `prepare` returns a typed error (`PrepareError::Mismatch(String)` / `Other(String)`)
   so that `open` can tell them apart.
2. `Results` trait (`database.rs`): `fn replace(&mut self, table: &Table) -> Result<u64, String>`
   (rows removed). `SqliteResults::replace`, one immediate transaction:
   - read the file paths named by the old rows: the old table's columns may differ, so
     read the column names with `pragma_table_info` and take the result column if it is
     there; keep only paths `database.rs` allows for this table (same rule as `remove`);
   - `DROP TABLE`, then what `prepare` does for a missing table (create, write the
     fingerprint into `plexure_tables`);
   - after commit remove the files and the folder (as `clear` does).
   `Unusable::replace` is an error.
3. `engine/stored.rs` `clear_node`: if the node is in `mismatched`, call `replace`,
   move the table into `tables` as `Ok`, drop it from `mismatched`; warnings as for
   `clear`. `Engine::clear_results` then schedules as now, so the node computes and
   stores.
4. Snapshot: `storing` gets `resettable: BTreeMap<NodeId, u64>`: the mismatched nodes
   with the number of rows of their old table (counted once in `open`, so no query is
   needed). `live_view.rs` enables Clear for them, and the disabled text adds "Clear its
   stored results to start a new table." `clear_dialog.rs` says for them: "The table of
   this version no longer fits; clearing deletes its N rows and makes a new one."
5. CLI: `plexure clear NODE` goes through the same engine call, nothing else to do.
   `plexure show` lists the node as "table out of date: clear or change the version".

## Changes

- `crates/plexure-core/src/database.rs`: `mismatched`, `Results::replace`.
- `crates/plexure-cli/src/results_db.rs`: typed error from `prepare`, `open` fills
  `mismatched`, `SqliteResults::replace`, message text.
- `crates/plexure-core/src/engine/stored.rs`, `engine.rs` (`disabled` stays for the
  others), the snapshot type of `storing` (`state.rs` or where `StoredTable`/`storing`
  is defined).
- `crates/plexure-ui/src/live_view.rs`, `clear_dialog.rs`.

## Tests

- `results_db.rs`: a table made, rows with files stored, the graph changed (another
  column) → `open` puts the node in `mismatched`; `replace` → files gone, table has the
  new columns and fingerprint, `prepare` now succeeds. Same for a fingerprint change.
- Engine test (`engine/tests.rs`): mismatched node, `clear_results` → node runs and its
  result is saved.
- `tests/lib/test_store.py`: end to end with the CLI session if there is a pattern for
  it there (change a script's upstream binding, `plexure clear`, result stored).
- kittest: Clear button enabled with the hover text for a mismatched node.

## Docs

- Spec, "persist": what happens on a mismatch and that Clear resolves it.
- Guide: the paragraph on `version` says Clear is the other way.

## Out of scope

- Keeping the old rows (that is what a new `version` is for; the explorer, plan 08,
  can delete old versions).

## Done

As planned, with these differences in detail:

- `Database::mismatched` holds a `Mismatched { table, rows }`: the row count is taken in
  `open` with the table, and `Storing::resettable` (`Engine::resettable`) comes from it.
- `Results::replace` has a default which is an error, like `migrate_table`, so `Unusable`
  (and the test fakes) need nothing. `SqliteResults::replace` reads `format`/`result` of
  the old rows only if the old table has both columns, and removes files through `remove`,
  i.e. only what `database::parts` allows for the table (same name, so same folder);
  tested with rows naming another table's folder and a file outside the data storage.
- Clear did not compute anything again, so scheduling alone would not have stored the
  node's result: `clear_results` now has nodes whose table was made again computed again
  (`redo` + `invalidate`, only those, as `recompute` does for a node), so that the
  current result is stored too.
- The Clear button was not disabled for such nodes (it is shown for every node which keeps
  results); only its hover text and the warning in the menu changed.
- The node report is printed by `plexure status`, not `show`: `NodeReport::out_of_date`
  adds "table out of date (N rows): clear or change the version".
- A table of files whose data storage is missing is not resettable: the error of the
  data storage stays what keeps it from storing.
- The end-to-end test is in `crates/plexure-cli/tests/cli.rs` (sessions with a real
  worker), as `tests/lib/test_store.py` only tests `_store`. No example: it needs a script
  which changes between runs.
- `nix fmt` formats no `.rs` file in this checkout ("no formatter for path"), so the Rust
  code was formatted with `cargo fmt --all`, which also formatted `graph_view.rs` of plan
  01.
