# 08 Scopes: a tree of directories of values, owned by the session; tabs are leaves

## Goal
One concept for every set of parameter values: the **scope**. Scopes form a tree with
several top-level scopes, like directories. A scope holds the values it sets, like files
named after the parameters. A **tab** is a scope too: a leaf, often an empty one. A value
is found by searching from the tab up the tree until a scope sets it. If no scope does,
the parameter's default is used, and without a default the parameter is unset and what
needs it cannot be computed. Scopes can be created, renamed, moved and deleted at will,
and moving one is like moving a directory: everything below it now inherits from its new
parent.

```
/Default            method=fft
/Default/tuning     step=0.1
  📈 spectrum        (a tab: sets nothing, so method=fft, step=0.1)
  📈 spectrum (2)    method=exact
/Sweep              method=exact, step=1
```

Example: the user opens the `spectrum` plot while `/Default/tuning` is selected. The tab
is created under `tuning` and stays there whatever is selected later. They drag the tab
to `/Sweep`, and it now shows `method=exact, step=1`. `plexure set --scope /Sweep
step=2` changes it for every tab below `/Sweep`.

## Findings
- **Today** (decisions 0009, 0011, 0013):
  - The engine has contexts in a tree below `ROOT`. A context sets some parameters and
    inherits the rest, and contexts agreeing on a node's values share its instance
    (run, result).
  - The root holds the values of the inputs. It computes every node not on demand;
    other contexts only compute what is demanded in them.
  - Scopes are contexts made by the UI below the root, kept per file by the UI
    (`scopes.rs`), so each web client has its own.
  - Tabs with fixed values are unnamed contexts below the scope they were opened from
    (`tab_values.rs`, `Fixed`). `sync_contexts` derives all of it every frame.
  - The session maps each client's context ids (`ClientContexts`). Jobs make contexts
    below the root (`FIRST_SESSION_CONTEXT`), and overrides hidden ones
    (`FIRST_HIDDEN_CONTEXT`).
- **Of the root only:**
  - debug display (plan 14 changes it);
  - metadata editing;
  - browser nodes computed in browsers;
  - `plexure set`, the command line's values, and `plexure show --with`, which makes a
    temporary context below the root (`Session::open_context`).
- Parameter identity for saving is label and type (`Identity`). Jobs are kept by the
  session in `plexure_jobs` of the file's results database.

## Decisions
All the maintainer's, from the discussion of 2026-12-09, unless marked otherwise.
- **A tree with several top-level scopes.**
  - The engine's `ROOT` becomes a hidden, empty context: it sets nothing and is never
    shown. Every scope is a context below it.
  - On load, `/Default` is created if no top-level scope has that name. It is not
    otherwise special: it can be renamed, moved or deleted like any other.
- **Lookup is a directory search.** From the tab (or the selected scope) upward, the
  first scope that sets the parameter gives its value. Past the top it is the default:
  the parameter's own, or the value a defining node returned. Without one the parameter
  is unset, and what needs it waits, as today for a parameter without a value.
  - "Set to `None`" (for an optional parameter) and "not set here" are different
    things. "↺" removes the scope's own value.
  - Limits of node-defined parameters are those in effect in that scope.
- **A tab is a leaf scope.**
  - It is created below the scope selected when it is opened, and stays there: it no
    longer follows the selection. It can be moved to another scope, by dragging it in
    the tree (plan 09) or by "Move to scope…" in its menu.
  - It sets nothing at first. "📌 Values" sets values in it, which replaces the fixed
    values of decision 0011.
  - Nothing can be below a tab.
  - Closing a tab removes its scope and its values (by convention). "Duplicate tab"
    copies it with its values.
- **The session owns the tree** (multi-user is not a goal):
  - Every UI of the session shows the same scopes, and the command line sees them too.
  - Tab leaves belong to the UI that opened them: each UI lists the shared scopes and
    its own tabs. Other UIs' tabs still move with their scope, and move up when it is
    deleted.
  - The **selected scope** is per UI, saved with the UI's state. It is what Parameters
    and Nodes show, where typed values go, and where new tabs are created.
- **Paths.** Sibling names are unique, and `/parent/child` addresses a scope.
  `parent/child` is the same: a relative path is resolved from the top.
- **Deleting** a scope moves what was below it, scopes and tabs, up to its parent, so
  the UI does not suddenly change. Deleting is refused while a job uses the scope, and
  the refusal names the jobs. Jobs are never deleted with a scope.
- **Moving** is refused when it would put a scope below itself, or next to a sibling
  with the same name. Everything below the moved scope then takes the values of its new
  parent.
- **Where values are written:**
  - typing in Parameters: the selected scope;
  - the "📌 Values" of a tab: the tab;
  - a row selected in a table (`@select`): the tab of the table;
  - setters of interactive plots: the plot tab's parent scope, so that they act on more
    than the one tab;
  - `plexure set --scope PATH`: that scope, created if missing (`/Default` without
    `--scope`).
- **Command line.** `--scope PATH` names a scope, created when missing. `--with k=v`
  stays: one-off values for that command, below `--scope` (or `/Default`).
- **Jobs have a scope**:
  - A job made in the UI or by the CLI is associated with a scope: the selected one by
    default, or `--scope` for the CLI. Its combinations are contexts below that scope,
    setting only the job's axes.
  - Jobs in code (plan 11) use `/Default`, found by path and created if missing.
  - An automatic job starts over when its scope's values change, or a value above it.
    A job started once keeps the values it started with.
  - Moving the scope moves the job's combinations along.
  - The job's scope is saved with the job (`Job::scope`, by the scope's id).
- **Computed without a UI**: the session demands everything not on demand in
  `/Default`, as the root was before. A headless session (`plexure start`) therefore
  behaves as today. Other scopes compute only what is demanded in them.
- **Metadata stays global** (maintainer's decision): a table of metadata is one set of
  records in the database for every scope, as it is now. Records are found by their key
  (the parameters the table is kept by), so every scope and tab with the same key
  values sees the same records.
  - Editing (layers on images, drafts, undo) is possible from an image tab in any
    scope. It edits the records of the key values that tab shows. Until now it was of
    the root only: `engine/annotating.rs` takes the key from `ROOT`, and will take it
    from the tab's context instead.
  - Drafts are global too, one set per table. Save and Revert act on all of them, not
    on one scope's.
- **Browser nodes computed in browsers** (assumed here, for the maintainer to correct):
  they move to "in the selected scope", with the runs following the values there. If
  that proves too large for this plan, they stay tied to `/Default`, and the plan's
  `## Done` says so.
- **Saving.**
  - The session keeps the scopes (id, name, parent, values by parameter identity) per
    file in the results database (`plexure_scopes`, next to `plexure_jobs`, which refer
    to them). This bumps `FORMAT`.
  - UIs keep their tab leaves (parent scope by id, values) and their selected scope in
    their own state (`SCHEMA_VERSION`).
  - Old saved scopes and root values are discarded, as the rules for the schema say.
- **Replaces**:
  - decision 0013 (scopes of the UI), with a new record;
  - the part of 0011 on fixed values (tabs are scopes);
  - the part of 0009 on the root holding the inputs.
  - 0011's derivation of contexts every frame stays, for the tab leaves.

## Design
- **Core** (`plexure-core/src/scopes.rs`, new, pure):
  - `ScopeTree` with `Scope { id: ScopeId, name, parent: Option<ScopeId>, values:
    Vec<(Identity, Option<String>)> }`;
  - `create`, `rename`, `move_to`, `delete` (with the rules above, and "used by jobs" as
    an argument), `path`, `resolve(path)`, `ensure_default()`.
  - What the engine is told comes from the tree: one context per scope, with the
    scope's values resolved by identity against the graph (as `values_of` does now).
- **Engine**:
  - `ROOT` sets nothing and demands nothing by itself: the root's special demand
    (everything not on demand) moves to a context the session names. `ParamState` of
    the root (entered values, `keep_recent`) moves with the values into the scopes.
  - `engine/annotating.rs`: the key of an edit comes from the context of the tab
    edited in (`annotation_values(context, …)`), not from `ROOT`. Records and drafts
    stay one set per table.
  - Check what else is root-specific:
    - `Engine::set_debug`;
    - `select_stored`;
    - restoring (`awaiting_restore`);
    - `Engine::use_branches` for the root graph (`graph_in`);
    - annotating.
- **Session** (`session.rs`):
  - `Computed::scopes: ScopeTree` per kept file, loaded from and saved to the results
    database, and applied to the engine as contexts from a range of their own, with
    `/Default` demanded fully.
  - Client contexts (tab leaves, `--with`) hang below scope contexts: `SetContext`'s
    `parent` may name a scope.
  - Jobs take their scope's context as the parent of their combinations.
  - Deleting a scope refuses when `Jobs` uses it, and otherwise re-parents client
    contexts below it.
- **Protocol** (`frontend.rs`):
  - `UiAction::CreateScope { parent, name }`, `RenameScope`, `MoveScope { id, parent }`,
    `DeleteScope`, and `SetParameter`/`UnsetParameter` with a `scope`;
  - `Snapshot::scopes` (the tree with values, as the snapshot of the parameters in each
    is today: `ContextSnapshot` per scope);
  - `UiAction::SetContext { parent }` may be a scope (`ContextParent::Scope(id)`).
- **Command line** (`command.rs`, `client.rs`):
  - `--scope PATH` on `set`, `show`, `job`;
  - `plexure scope list|create|rename|move|delete`.
- **UI**:
  - `scopes.rs` becomes the view of `Snapshot::scopes` plus the UI's selected scope and
    tab leaves.
  - `Fixed` becomes `TabScope { parent: ScopeId, values, title }`. `sync_contexts`
    sends one context per open tab, below its scope's context (always, also without
    values: a tab is a scope, and this gives every tab a context of its own).
  - `in_scope` opens the tab of the node below the selected scope if there is one with
    no values of its own, else makes a new one.
  - "Move to scope…" in the tab's menu.
  - Titles: ` · NAME` (the parent scope's name) while the file has more than one scope;
    the tint of the scope as now; hover with the path.

## Steps
1. Core tree and engine: `scopes.rs`, the empty `ROOT`, the session's `/Default` demand,
   with engine tests. Nothing visible changes: one `/Default` holds what the root held.
2. Session, protocol, database and CLI: the tree in the session (`plexure_scopes`), the
   actions, `Snapshot::scopes`, `--scope`, `plexure scope …`.
3. UI: tabs as leaves below a scope, the selected scope per UI, values written as
   above, "Move to scope…", the old UI scopes removed. The tree view is plan 09.
4. Jobs with a scope: `Job::scope`, combinations below it, delete refused while used,
   automatic jobs starting over on changes above them.

## Tests
- **Core**:
  - lookup through the tree, with "set to None" against "not set";
  - create, rename, move and delete, with the refusals (cycle, sibling name, used by a
    job), and children moving up;
  - paths, relative ones resolved from the top;
  - `ensure_default`.
- **Engine**:
  - an empty root computes nothing undemanded;
  - two top-level scopes with equal values share runs;
  - moving a scope recomputes only what changed for it.
- **Session**:
  - scopes survive a restart (database);
  - two clients see the same tree and only their own tabs;
  - deleting a scope with another client's tab below re-parents it;
  - a job's scope blocks deletion.
- **CLI**: `set --scope` creates and sets, `--with` stays one-off, `scope move`.
- **UI** (`egui_kittest`):
  - a tab opens below the selected scope and stays when the selection changes;
  - "Move to scope…";
  - a row selection writes into the tab, a plot setter into its parent;
  - closing a tab drops its values;
  - editing metadata in an image tab below another scope edits the records of that
    tab's key values, which a tab in a third scope with the same key values shows.
- Python/e2e: none new, beyond the CLI tests in Rust.

## Docs
- Spec: "Contexts", "Scopes" and "Values per tab" rewritten as one section on scopes
  (tree, lookup, tabs as leaves, paths, moving, deleting, the command line); "Jobs"
  (their scope).
- Guide: scopes and tabs.
- Architecture: the session owns the scopes.
- Whitepaper: the instantiation by scopes, if it describes contexts.
- AGENTS.md at the end of the set: Contexts, Values per tab, Scopes.
- Decision records replacing 0013 and parts of 0009 and 0011.

## Out of scope
- Scopes from code (`plexure.job(..., scope=…)`).
- Several users.
- Undo of moves.

## Done
Built in four steps, as planned; the decision record is 0031 (it replaces 0013 and, in
part, 0009, 0011 and 0024). What differs from the plan:

- **The root's special role is a general "main context"** (`Engine::set_main`), not
  something scope-specific. It carries everything that was "of the root": computing
  every node not on demand, debug display, browser nodes in browsers, the default of
  metadata editing and the methods without `_in`. The engine's root is dormant while
  another context is main (it resolves nothing, so it keeps no result alive and cannot
  be given values) but keeps the defaults and limits, which every top-level scope
  inherits. A bare `Engine` and the browsers' `Follower` engines have the root as main.
- **Browser nodes stay tied to the main scope** (`/Default` at load), the plan's
  fallback: "the selected scope" does not fit one engine with several UIs, each with its
  own selection.
- **The main scope is kept by id**, not by name: it stays the main one when renamed or
  moved, and when it is deleted nothing computes unasked (`NO_MAIN`) until `/Default` is
  made again (load, or a command without a scope: `ensure_main`). A later load looks for
  `/Default` by name again.
- **Values: the engine is authoritative while a graph is loaded.** The tree pulls them
  from the scope contexts (`ScopeTree::pull`) before saving, editing and reloading, and
  applies them after; so rows selected, plot setters and typing need no hook. The old
  `saved_values`/`restore_values` of the engine remain for the browsers' engines and
  tests, but the session passes nothing: the limits of node-defined parameters are no
  longer seeded before their node runs.
- **Saving: one JSON document per script** in `plexure_scopes` (the scopes and the next
  id, so that ids of deleted scopes are not given again), not a row per scope, and no
  `FORMAT` bump (the table is made when first written, like `plexure_jobs`; a bump would
  have made every results database unreadable). Nothing is written for the tree a
  session makes itself, so looking at a file creates no database. `SCHEMA_VERSION` is 45:
  old UI-saved values and scopes are discarded.
- **A unified context id space instead of `ContextParent::Scope`**: a client names a
  scope by the id of its context (`ScopeTree::context`, `ScopeSnapshot::context`), so
  every action and query with a `context`, and `SetContext::parent`, work on scopes with
  no new field; ids of clients stay below `FIRST_SCOPE_CONTEXT`, `0` is the main scope.
- **Scope actions have no error channel** (`CreateScope`, `RenameScope`, `MoveScope`,
  `DeleteScope`); the UI checks names against `Snapshot::scopes` and waits for a scope
  it just asked for. Deleting a scope whose child's name clashes with a sibling at the
  parent renames the child `name (2)` (the plan left it open). Contexts of clients below a
  deleted top-level scope go below the main scope.
- **`plexure show --scope` does not create the scope** (`set --scope` and `job --scope`
  do). A scope made by a command which then fails is removed again (`set`), or made
  only after the job has been checked (`job`).
- **Tabs**: every tab is a context of its own below its scope, also without values,
  except a tab of a browser node in the main scope with no values (where the browser
  computes it). Titles say ` · scope` only while there are several scopes. A tab's
  tint follows its parent scope. `Fixed` kept its name (`Fixed { values, scope, title,
  id, … }`) instead of becoming `TabScope`. `ContextSnapshot` also carries `selected` and
  `annotations`; `UiAction::Annotate` and `Unselect` have a `context`.
- **Jobs** (`Job::scope`, by id, `None` is the main scope, which is what the command
  line gives without `--scope`; the UI gives the selected scope): combinations are
  contexts below the scope. A job run once keeps the values its scope had when it
  started (`Jobs::keep_values`, the session passes `ScopeTree::effective`); an automatic
  one starts over when the values in effect in its scope change, in it or above it, or
  when it is moved (`Jobs::scopes_changed`, excluding the parameters its axes set).
  Deleting a scope is refused with the job titles (`Jobs::using`; a job without a scope
  uses the main one), and the UI disables the button saying which jobs. `JobStatus::scope`
  is the path, filled in by the session. The job editor has a scope row (while there are
  several scopes); saving or starting a job in a scope which is not there fails.
- Not done, as out of scope: scopes named from code, several users, undo of moves.
