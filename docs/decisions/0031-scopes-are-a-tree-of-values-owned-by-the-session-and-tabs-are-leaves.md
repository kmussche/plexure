# 0031 Scopes are a tree of values owned by the session, and tabs are leaves

- Status: accepted
- Date: 2026-12-10
- Commit: feat: scopes are a tree of values owned by the session, tabs are leaves below them
- Replaces: 0013, and in part 0009 (the root as the inputs), 0011 (fixed values per tab) and 0024 (jobs below the root)

## Context
Values of parameters lived in three places which looked alike and were not: the inputs
panel (the engine's root), scopes (contexts of the UI, per client, 0013) and the fixed
values of a tab (unnamed contexts of the UI below a scope, 0011). The command line could
only set the root, jobs ran below the root, and nothing but the root could have its
debug display, metadata edited or browser nodes computed. The maintainer wanted one
concept, like directories: a tree with several tops, in which a tab is a leaf, which
the command line and jobs can use too.

## Decision
- **One concept, the scope.** Scopes form a tree with several top-level scopes. A scope
  holds the values it sets, by parameter identity (label and type). A value is found by
  searching from the scope up until one sets it; past the top it is the parameter's
  default, else unset. "Set to no value" and "not set here" differ; "↺" removes the
  scope's own value. Sibling names are unique, `/parent/child` is a path, and a relative
  path is resolved from the top.
- **The session owns the tree** (`plexure-core/src/scopes.rs`, `ScopeTree`, kept per file
  in `Computed`), so every UI and the command line see the same scopes. Each scope is a
  context of the engine from `FIRST_SCOPE_CONTEXT` on (`ScopeTree::context`), below its
  parent's; the engine's root is hidden and empty (dormant: it resolves nothing, so it
  keeps no result alive) and sets nothing. The engine is authoritative for values while a
  graph is loaded: rows selected, plot setters and typing all write into the contexts,
  and the tree takes them back (`pull`) before it is saved, edited or applied again after
  a reload.
- **The main context.** What the root alone did moves to a context the session names
  (`Engine::set_main`): it computes every node not on demand, so a headless session
  behaves as before; debug display, browser nodes computed in browsers and the context
  of methods without `_in` (and so the default of metadata editing) are its. The main
  scope is the scope called `/Default` when the file was loaded, made if no top-level
  scope has that name, and stays the main one when renamed or moved (it is kept by id).
  If it is deleted nothing computes unasked until a command makes one again. Browser
  nodes stay tied to it (the plan assumed "the selected scope", which does not fit one
  engine with several UIs).
- **Saving.** The session keeps the tree in the results database, in the table
  `plexure_scopes`, as one JSON document per file (the scopes with their values and the
  next id, so that the ids of deleted scopes are not given again), written when it
  changed, also for scripts without `persist` nodes. It is made on first write, so no
  `FORMAT` bump was needed and nothing is written for a tree the session made itself.
  The UI no longer saves values; old saved values and scopes are discarded
  (`SCHEMA_VERSION`).
- **Naming scopes in the protocol.** A client names a scope by the id of its context, in
  the id space it uses for its own contexts (`ClientContexts::engine_id` passes scope
  ids through, `0` is the main scope), so every action and query which has a `context`
  works on scopes, and `SetContext::parent` may be one. There is no `ContextParent`.
  `UiAction::CreateScope`, `RenameScope`, `MoveScope` and `DeleteScope` have no error
  channel: the UI checks names against `Snapshot::scopes` first. `Snapshot::scopes` lists
  them, each with the values it sets and what its context has.
- **Tabs are leaves.** A table, image or value tab is a context of its own, below the
  scope selected when it was opened, and stays there when the selection changes; it
  sets nothing until "📌 Values" fixes some in it, which replaces the fixed values of
  0011; "Move to scope…" gives it another parent, "Duplicate tab" copies it with its
  values, and closing it drops them. Tabs belong to the UI which opened them: others
  list the shared scopes and their own tabs, and a tab follows its scope when it is moved
  and goes up when it is deleted (`ClientContexts::reparent`). One exception: a tab of a
  browser node in the main scope with no values is shown from the main scope, where the
  browser computes. 0011's way stays: `sync_contexts` derives every context from what
  is open every frame and sends the differences, now for the tab leaves.
- **The selected scope is per UI**, saved with its state (by id; one not there any more
  is the main one). It is what Parameters and Nodes show and where typed values and new
  tabs go. A row selected goes into the tab of the table, a setter of a plot into the
  plot tab's parent scope so that it acts on more than the tab, `plexure set --scope PATH`
  into that scope (made if missing; the main scope without it).
- **Moving, deleting.** Moving is refused below itself or next to a sibling of the same
  name; what is below the scope takes the values of its new parent. Deleting moves what
  was below it, scopes and tabs, up to its parent (a child whose name clashes there is
  renamed `name (2)`); contexts below a top-level scope go below the main scope. It is
  refused while a job uses the scope, naming the jobs.
- **Metadata stays global**: one set of records and drafts per table, found by the key
  values; editing from an image tab uses the key values of that tab's context.
- **Jobs have a scope** (`Job::scope`, by id, saved with the job). The combinations of a
  job are contexts below its scope's, setting only the axes; without a scope (jobs from
  the command line without `--scope`, jobs saved before) it is the main scope, and that
  counts as used for deleting. The UI offers the selected scope and a choice, the
  command line `plexure job --scope PATH` (made if missing, after the job has been
  checked, so a job which cannot run leaves no scope). An automatic job starts over when
  the values in effect in its scope change, in it or above it, or it is moved
  (`Jobs::scopes_changed`, called with the tree before jobs advance; parameters its axes
  set do not count). A job run once keeps the values its scope had when it started
  (`Jobs::keep_values`, set in every combination). The refusal to delete comes from
  `ScopeTree::delete` given the titles from `Jobs::using`. Exports are those of
  0024/0025, unchanged.
- **Commands.** `plexure scope [create|rename|move|delete]`, `--scope` on `set`, `show`
  and `job`; `show --scope` needs the scope to exist; `--with` stays one-off, in a
  context below the scope.

## Alternatives
- Scopes kept by each UI, as in 0013: a second UI or the command line would not see
  them, and jobs could not use them.
- One database row per scope (the plan): a document per file is written and read at
  once, and needs no `FORMAT` bump, which would have made every results database
  unreadable.
- `ContextParent::Scope(id)` and a `scope` field on every action: the unified id space
  needed neither.
- Keeping `/Default` special by name: it is only the scope the session makes at load
  and computes in.
- Browser nodes in the selected scope: one engine serves several UIs, each with its own
  selection.

## Consequences
- Anything which acts "where the user is" names a scope's context; actions without one
  mean the main scope. A new thing which is "of the root" is of the main context.
- Values come back with the file, also in headless sessions, so a session started again
  has what the last one had. A results database is created on the first change of a
  value.
- The limits of parameters a node defines are no longer saved and seeded before their
  node runs; they arrive when it runs.
- Context ids: clients `[1, 1<<30)`, scopes `[1<<30, 1<<31)`, the session's (jobs)
  `[1<<31, 3<<30)`, hidden ones above.
- Not built: scopes named from code, several users, undo of moves.
