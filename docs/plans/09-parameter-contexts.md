# 09 Parameter contexts (engine core)

To be split into commits in the order of "Steps"; the first one changes nothing
the user sees.

## Goal

The engine of a file computes nodes under more than one set of parameter values at
once. Values come from a **tree of contexts**: the root is what the inputs panel shows,
and a child sets some parameters and takes the others from its parent. Every request
to the engine names a node *and* a context. Underneath, identical work is done once:
`(node, context)` resolves to an **instance**, a node with the values of exactly the
parameters its result depends on, and contexts that agree on those values share it.

Nothing is visible yet but a command (`plexure show --with`); plans 10–13 are the
users: sweep combinations, tabs with fixed values, overrides in code and scopes are
all contexts.

## Model

```rust
struct Context {
    id: ContextId,                         // 0 = root
    parent: Option<ContextId>,             // None only for the root
    values: BTreeMap<ParamKey, Option<String>>, // set here (text, as set_parameter takes it)
    priority: Priority,                    // Foreground | Background (sweeps)
    confirmed: BTreeSet<NodeId>,           // confirm nodes run without asking (sweeps)
    demanded: BTreeSet<String>,            // open views by node name, as set_demand today
}
// value(p, c) = c.values[p] if set, else value(p, c.parent); the root as today.

/// Exists (cache.rs): the values of the node's parameter set under the branches those
/// values choose, plus digests of the stored data it queries.
struct Key { params, data }

#[derive(Hash, Eq)]
struct Instance { node: NodeId, key: Key }   // what is computed, cached, stored

struct InstanceState {
    state: NodeState,      // Pending, Running{run}, Done{run, output}, Failed, Blocked, …
    inputs: Vec<Arg>,      // per input: an upstream Instance, a value, a constant, absent
}

enum Resolved {            // what a context sees of a node
    Is(Instance),
    Missing(Vec<ParamKey>),   // a parameter has no value: today's NodeState::Waiting
    Deciding(Instance),       // its branch waits for this decision node's result
}

struct Engine {
    graph: Graph,                              // with all branches
    chosen: HashMap<ChoiceVector, Graph>,      // Graph::choose per distinct choice, memoized
    contexts: BTreeMap<ContextId, Context>,
    params: BTreeMap<ContextId, Params>,       // per context, see "Parameters"
    resolved: BTreeMap<ContextId, Vec<Resolved>>, // per node
    instances: HashMap<Instance, InstanceState>,
    runs: Runs,                                // RunId -> Instance
    // memory, stored, metadata, … as now, keyed by Instance where they were by node
}
```

## Decisions

- **Context tree as the API, instances underneath** (T2). Requests, demand, actions and
  snapshots are per `(node, context)`; only the engine knows instances.
- **Same values, same instance, in every context.** Recompute in one context refreshes
  every context resolving to that instance; that is intended (same values, same result;
  Recompute is for what the engine cannot see change).
- **One engine, one worker, one run numbering** per file. The driver and session hardly
  change: no engine per context, no forwarding of results between engines.
- **Actions write into the context they come from**: setting a parameter, selecting a row
  (`@select`), a setter of an interactive plot. Metadata editing (drafts, Save) and debug
  display stay in the root (v1).
- **Clear is per node**, as stored results belong to the node: it drops every instance of
  the node and of what is downstream, in all contexts.
- **Contexts may choose other branches**, sweeps included (a sweep may vary the condition
  of a `conditional`): each distinct choice has a chosen graph of its own. No limit on
  how many; the user watches memory with the indicator at the top right (maintainer's
  decision).
- **A value a child sets which the child's limits refuse makes the parameter missing
  there** (as in the root today); it is not clamped and the parent's value is not used
  instead (maintainer's decision).
- Rejected alternatives, for the record:
  - an `Engine` per context following the root (`Engine::follow`, as browser engines):
    plumbing between engines (forgetting runs another engine uses, adopting cached
    results, refreshing the database), no sharing between siblings, and overrides in
    code would need the root to depend on a context engine;
  - states per `(node, context)` inherited from the parent like values (T1): shares only
    along the path to the root; deciding that a node is "unaffected" needs comparing keys
    anyway, which is what instances do;
  - a worker process per context: nothing shared in memory, an import per context. It
    remains an option later for background sweeps of `persist` nodes only;
  - copies of nodes in the graph; switching values temporarily in one engine.

## Engine

- **Resolution** (`engine/resolve.rs`, new part, pure): for each context, per node in
  topological order of the context's chosen graph: the choice vector from the context's
  values (conditions which are parameters) and from decision instances that are done
  (conditions which are nodes; until then `Deciding`); then `Key::of(parameter_set,
  values)` → `Instance`; then its `inputs` (an input bound to a node gets that node's
  instance in the same context; plan 12 adds edges with overrides). Re-resolve a
  context when its values, an ancestor's values, a decision or the graph change.
- **Chosen graphs**: `chosen` memoizes `Graph::choose` per choice vector; drop entries
  no context uses. No cap on their number (see "Decisions"). Everything the engine reads from "the graph in use" today
  (`parameter_set`, `parameter_in_use`, `inactive`, `on_demand`, keys of tables) is read
  from the graph of the context's choice.
- **Wanted instances**: an instance is wanted if some context demands its node (or the
  node is needed as today by `Engine::needed`: not lazy, consumers to run) and it
  resolves to it, or a wanted instance takes it as input. Its priority is the highest of
  the contexts wanting it. The scheduler (`schedule`) starts foreground instances first
  and background ones only when no foreground instance is ready or running. A
  background run already started is not cancelled when foreground work comes; it
  finishes (maintainer's decision). `Engine::foreground_busy()` says whether there is
  foreground work, for the session (plan 10 starts no combination meanwhile).
- **Not wanted any more** (today's invalidation): a running instance nobody wants is told
  to stop if cancellable (`Request::Cancel`, as stale runs today) and otherwise left to
  finish, its result stored if `persist` as today; a done one is dropped and its run
  forgotten, unless `cache` keeps it (`cache.rs` decides which unwanted instances stay,
  as it decides which runs today). No memory budget besides that (maintainer's
  decision): the instances of an open tab are kept like today's results, those of a
  sweep's context go when it is dropped. The UI keeps the previous result under the spinner as
  now (it holds the data; the engine has told the worker to forget the run).
- **Recompute(node, ctx)**: the instance ctx resolves the node to, and the instances
  downstream of it that are wanted, get new runs.
- **Confirm**: an instance waits as `Blocked`; confirming the ticket confirms the
  instance. A context's `confirmed` nodes are not blocked.
- **Persist**: lookups and writes by instance key, as `Engine::stored(node, key)` does.
  Writes refresh history digests (`Engine::refresh`) for all contexts.
- **Debug display**: root only; a debugged node's root instance is not shared (add a
  debug marker to its identity), as a debugged node has no cache or persist key today.
- **Browser nodes**: browsers follow the root only (`Follower`, snapshots as today). In
  other contexts the server computes browser nodes (as `set_without_browsers(true)`);
  agreed, browser nodes are not expected in sweeps.

## Parameters per context

`engine/params.rs` keeps today's rules for the root. A child context keeps, per
parameter it sets, its entered value; everything else is inherited. Node-defined
parameters (`Parameter[T]` nodes, plan 07's optional ones) get their limits, defaults
and "in use" from the defining node's instance *in that context*, which may differ from
the parent's; a value set in a child that the child's limits refuse makes the
parameter "missing" there, as the root does today. Unsetting in a child means
inheriting again.

## Interface

- `crates/plexure-core/src/frontend.rs`:
  - `UiAction::SetContext { id, parent, values }` (create or replace),
    `DropContext { id }` (and its descendants);
  - actions that concern values or nodes get `context: ContextId` (default root, serde
    default, so existing clients are the root): `SetParameter`, `UnsetParameter` (new,
    children only), `SelectRow`, `Recompute`, `Confirm`, `Demand`;
  - `Snapshot` keeps today's fields for the root and adds `contexts: Vec<ContextSnapshot
    { id, parent, values, params: Vec<Param> /* effective, with in_use and limits */,
    nodes: Vec<NodeState> /* resolved, per node */ }>` for contexts made by this client.
    Background contexts (sweeps) are not in snapshots.
- Web server: context ids are per client (the server maps them, as it unions demand);
  a client's contexts are dropped when it goes (its event stream ends). Sweep contexts
  belong to the session (ids from a range clients do not use).
- Session (`session.rs`): contexts belong to the shown file; after a reload they are set
  again from the UI (by parameter identity) or dropped. Nothing of them is saved by this
  plan: after a restart the UI makes them again from its saved state (plans 11, 13).
- CLI: `plexure show NODE --with name=value …` computes in a temporary child of the
  root, prints, drops it; the session's values do not change.

## Steps (one commit each)

1. **Re-key**: `instances` replaces `nodes: Vec<NodeState>`, with the root as the only
   context; `node_states()` returns the root's resolved states. All engine tests pass
   unchanged and snapshots are identical.
2. Chosen graphs per choice vector, resolution per context, `Resolved::Deciding`.
3. Contexts in the engine: tree, parameters per context, wanted/priority, actions with a
   context; engine tests.
4. Frontend types, snapshot, web per-client ids, session, `plexure show --with`.
5. Spec, architecture, whitepaper.

## Tests

- Engine: a child setting `frequency` shares the instance of a node not depending on it
  with the root (one run); two siblings with the same value share everything; changing
  a root value reaches a child that does not set it; a child setting a condition
  chooses another branch only there; a decision node in a child decides for that child;
  Recompute in a child also refreshes the root when they resolve to the same instance;
  a background context runs only when the foreground is idle; a node-defined parameter
  has other limits in a child whose defining instance differs.
- Session: `plexure show NODE --with p=2` prints the value for `p=2`; the session's `p`
  is unchanged.

## Docs

- Whitepaper: evaluation under a tree of assignments; instances as (node, restriction
  of an assignment to the parameter set), which is why results are shared.
- Architecture: contexts and instances in the engine; resolution; wanted instances.
- Spec: contexts, instances, what is per context; guide: `plexure show --with`.

## Done

### Step 1

- `engine/instances.rs` (new part): `Instance { node, key: Option<Key>, debug }`,
  `InstanceState { state }` and `Instances`, which has the states by instance
  (`HashMap`) and `resolved: Vec<Instance>`, what the root resolves each node to.
  `node_states()` keeps its signature (a slice): `Instances` builds that view when
  asked and drops it on every change. Runs carry their instance (`Active::instance`);
  `done`, `failed` and `cancelled` write to it.
- No `Resolved` enum yet: the root resolves every node to an instance. A node missing a
  value is the instance with key `None` instead of `Resolved::Missing`, as today it has
  states other than `Waiting` there (`Pending` while the node defining a parameter
  runs, `Browser`, whatever the server says in a follower) and so needs a place for
  one. Step 3 can make that `Missing` per context; `Deciding` comes with step 2.
- The key of an instance is `Key::of` over the parameter set plus the data digests that
  are there; `Engine::identify` returns it with the key results are kept by, which is
  the same key when the node keeps results, is not debugged and all data is there. A
  debugged node's instance has `debug: true`.
- Resolution is sticky for now: a node is resolved again (in `schedule`, in topological
  order just before its state is made; in `follow` for the server's nodes) only while
  its state is not settled. A result stays with its instance until it is invalidated,
  as states per node did (turning debug display off keeps the result shown). Its
  unsettled state moves with the node to the new instance, which keeps the ticket of a
  call to confirm. Invalidation stays explicit (`invalidate` takes the state of the
  node's instance); step 3 replaces it by resolution and "not wanted".
- Memory (`cache`), stored results, demand, displays, warnings and
  `Runs::discard_of` stay by node: memory is by node and key already.

### Step 2

- `engine/chosen.rs` (new part): a `Choice` is the branch of every conditional binding
  (in the order of `Graph::conditionals`) and the optional parameters not used;
  `Chosen` has the graph of each choice some context makes (`HashMap<Choice, Graph>`,
  made from the graph as given with `Graph::choose_with`) and the choice of each
  context (the root only), and drops a graph as soon as no context makes its choice.
  The field `Engine::graph` is now the graph as given; `Engine::choice` computes the
  root's choice (its values, the decisions of results that are done,
  `Params::unused`) and `use_branches` hands it to `Chosen`. Everything which read the graph in use reads
  `self.chosen.graph(ROOT)`, which is also what `Engine::graph()` returns to
  snapshots; only what is the same in every choice (whether a node is a browser node,
  its storage, the source of a parameter, the conditional bindings themselves) reads
  the graph as given. Step 3 gives the functions which read `graph(ROOT)` a context.
- `Resolved` is `Is(Instance)`, `Missing(Vec<ParamKey>)` (the parameters without a
  value, from `Key::missing`) and `Deciding(NodeId)`; `Instance::key` is no longer an
  `Option`. A node which is no instance has a state of the context's own
  (`Resolution::own`), not one shared by instances with key `None`: in a child
  context such a node may be `Pending`, `Blocked`, `UpstreamFailed`… for reasons of
  that context only, so `Missing` is not only today's `Waiting` as the plan says.
  The state moves with the node between its resolutions as between instances.
- `Deciding` names the deciding node, not its instance: the decider may have none
  (missing a value, deciding itself), and what it is in the same context is found
  through that context's resolution, which a copy could only make stale.
- A node waiting for a decision still has the key of the values so far, and a result
  kept by it is found as before (`Engine::found` then makes the node that instance):
  the key of a kept result has the parameter set of the branches it was computed
  with, so it equals the partial key only where the choice added no parameters, and
  the same values chose it. Dropping that lookup would have changed what lazy deciders
  are computed for.
- Instances keep one `Resolution` per context in a map with only the root; the
  per-node methods still mean the root. With several contexts, `Instances::resolve`
  moving an unsettled state from one instance to another must not take it from other
  contexts resolving to the old one (step 3).

### Step 3

- API (`engine.rs`; `ContextId`, `Priority` re-exported by the crate, `engine::ROOT`
  is `0`): `set_context(id, parent, values: BTreeMap<ParamKey, Option<String>>,
  priority, confirmed: BTreeSet<NodeId>) -> Result<(), String>` (create or replace;
  refuses the root, an unknown parent and cycles), `drop_context(id)` (with what is
  below it), `has_context`, `set_parameter_in`, `set_parameters_in`,
  `unset_parameter(ctx, key)` (inherit again; nothing in the root), `select_row_in`,
  `select_stored_in`, `set_by_plot_in`, `recompute_in`, `confirm_in`, `resume_in`,
  `set_demand_in`, `node_states_in` / `params_in` / `graph_in` (`None` for an unknown
  context), `selected_in`, `run_params_in`, `foreground_busy()`. The root-only
  methods are wrappers of these. Demand is not part of `set_context`: a context shows
  what `set_demand_in` says (a sweep demands its targets).
- `engine/contexts.rs` (new part): `Context { parent, values, priority, confirmed,
  limits, unused, selected }`. A context below the root keeps the values it sets, and
  of parameters nodes define the limits and "unused" its own instances of those nodes
  returned last (until then its parent's: what was last known). `Engine::param_state`
  is the effective state: what the context sets, checked against its limits (refused:
  an error, so the parameter is missing there, nothing else); else the parent's, and
  for a node-defined parameter whose limits differ there, the parent's text checked
  again, or the default of the context's limits if the parent follows its default.
  Recent values (`keep_recent`) are remembered for the root's entries only.
- Below the root, only what a context demands or wants (`resume_in`, `recompute_in`)
  is computed, with what that needs, lazy or not: else every node would be computed
  in every sweep combination. The root computes as today. A node defining a
  parameter is needed in a context by any needed node taking the parameter, even one
  with a result (shared with the root for the same value): the limits there come from
  it. Nothing is looked up or loaded in a context for nodes it does not need.
- States are per instance and shared (`instances.rs`): there is a state only for
  instances some context resolves to. `resolve_in` moves an unsettled state to the
  new instance only if no other context resolves to the old one, and never over the
  state of an instance another context has. Two ways to drop results, replacing the
  old `invalidate`:
  - `let_go(ctx, nodes)`: the values of `ctx` changed (parameters, limits, unused,
    debug display in the root, `set_without_browsers`): `ctx` resolves the nodes
    again; an instance no other context resolves to loses its state (a run is stale
    and asked to stop, a result forgotten unless `cache` keeps its run). Changes of a
    context's values are compared in all contexts below it (`release_changed`).
  - `invalidate_in(ctx, nodes)`: the result itself is outdated (Recompute, colors,
    history and metadata data, a cleared table which no longer fitted): the state of
    the instance is dropped for every context resolving to it.
  An instance which no context resolves to is not kept for `cache`: the memory finds
  it again (`Origin::Cache`), as in the root before. An instance a context resolves
  to but does not need keeps its state (as a lazy node's result in the root), and a
  run of it finishes; only one nobody resolves to is stopped.
- `schedule`: every context's `use_branches`, then the foreground contexts (the root
  first), then the background ones, each over its own graph and order
  (`schedule_in`). Of an instance given a state earlier in the pass, a later context
  keeps the state unless its own does more (`does`: idle < blocked < the rest): a
  context which does not need it does not make it idle, one which asks to confirm it
  does not block what another runs without asking. If a background context started a
  run, the foreground ones are gone over again (a confirmation it made). A ready
  instance of a background context stays `Pending` while `foreground_busy()`, which
  is whether a run which is not stale is underway that a foreground context wants
  (`Active::background`, set at the start by the context's priority, cleared once a
  foreground context needs it). Kept and stored results are taken also meanwhile.
- Confirm: a ticket is of an instance (`Engine::confirmed: Option<Instance>`); a
  context's `confirmed` nodes are not blocked there.
- Debug display: `Instance::debug` only in the root; a run keeps its displays by its
  instance. Browser nodes: `Instance::browser` marks the root's instances of browser
  nodes in a server, so they are not those which the server computes in other
  contexts (`owns_in`).
- Recompute: the instance `ctx` resolves the node to and what is downstream there,
  and in every other context resolving the node to that instance, what is downstream
  there. `Runs::discard_of` is by key now: a run of the node for other values (a
  sweep's) is still stored. `Memory::fresh` stays one key per node.
- Clear: per node, over the graphs of all contexts; it drops what is kept (memory,
  database) for all values as before, and what is shown stays, as the existing test
  `clearing_removes_what_is_kept_but_not_what_is_shown` has it; nodes whose table no
  longer fitted are computed again in every context. "Drops every instance" is read
  as what is kept.
- Metadata: what a node is given is read with the values of its context
  (`annotation_data(ctx, …)`); saving drops what depends on a table in each context
  whose records changed, a changed table everywhere. Editing stays in the root.
- `set_graph` and `forget_values` drop the contexts below the root: their values are
  of the parameters of the graph which goes (the session sets them again, step 4).
- Selections are per context (`Context::selected`); `unselect` and `check_entry`
  are root only.
- No existing test was changed; `engine/tests.rs` declares the new module
  `engine/tests/contexts.rs`, and `instances.rs`'s test helper builds `Instance`
  with the new field.

### Step 4

- `crates/plexure-core/src/contexts.rs` (new, pure): `ClientContexts`, one per file a
  session keeps (`Computed::contexts`), maps what a client calls a context to the
  engine's id and back, and keeps who made it and what it has in view. The values stay
  in the engine (`Engine::context_values`, new; `Engine::parameter_identity`, new, the
  identity of `params.rs`). Ids of clients' contexts are given from 1 up and not
  reused; `FIRST_SESSION_CONTEXT` (`1 << 31`) and above are reserved for what the
  session makes itself (sweeps, plan 10). The mapping is in the session, not in
  `web.rs`: demand is unioned there too, and the web server only passes the client
  (`?client=` of `/events`, `ActionRequest::client`) and asks `Session::snapshot_for`.
  `/state.json`, events without a client and `Session::snapshot` have no contexts.
  The native app is client 0 (`ui.rs` takes `snapshot_for(0)`).
- Who may make contexts: the native app, the command line, and web clients whose
  stream of events is open (else nothing would drop them). A client's contexts are
  dropped in every file kept when its last stream ends (`Session::leave`).
- Frontend types as planned: `UiAction::SetContext { id, parent, values }`,
  `DropContext { id }`, `UnsetParameter { key, context }`, and `context` (serde
  default the root, left out of the JSON for the root) on `SetParameter`, `SelectRow`,
  `Recompute`, `Confirm`, `Demand`, and also `Resume` (same reason as Recompute).
  `SelectRow` became a struct variant with the `RowQuery` flattened, so its JSON is
  as before. `values` are `Vec<(ParamKey, Option<String>)>` (JSON maps cannot be keyed
  by a `ParamKey`), in `ContextSnapshot` too. A context's `Demand` is by name and its
  `debug` and `graph_version` are not used. `Snapshot::contexts` is left out of the
  JSON when empty; `Snapshot::from_json` checks the length of each context's `nodes`.
  `ContextSnapshot` has no graph: a context choosing other branches has other edges
  (`Engine::graph_in`), which plans 11 and 13 may want to show.
- Reload: `ClientContexts::set_graph` replaces `Engine::set_graph` in the session's
  reload: it reads every context's values by identity (label, type) before, and
  afterwards sets each again with the same id, parents first, with what it had in
  view; one whose parameter is gone is dropped with those below it, so the UI learns
  it from the snapshot. Loading another file starts with no contexts; those of a
  parked file stay with it.
- The web page notes the contexts it makes and their demand, and makes them again,
  one request after the other and parents first, when its stream of events opens
  again (the server dropped them), as it posts its demand again. Other actions are
  posted concurrently, so a child's `SetContext` sent right after its parent's may
  overtake it and be refused (plan 13 should send nested ones in order).
- Row selection in a context: `Driver::ask_row_in`.
- CLI: `Command::Show` has `with: Option<ShowWith { values, content, parts }>` and is
  answered by `Answer::Shown { report, content }`: the session fetches the rows, image
  or part (`command::fetches` decides, as the client did) before it drops the context,
  which takes the result with it, so `--with` prints everything `show` does. The
  context is the command line's (`Session::open_context`, `wait_for_context`,
  `close_context`); values are checked like `set` does, against the root's limits.
- Tests: `contexts.rs` (ids per client, demand, reload by identity),
  `frontend.rs` (old JSON is the root, new actions survive JSON), `cli.rs`
  (`contexts_are_those_of_a_client_and_go_with_it` over the router,
  `contexts_are_set_again_after_a_reload_by_the_parameters_they_set`), `commands.rs`
  (`show --with` for values and a data frame, the session's values unchanged), and a
  kittest with the `Mock`, which keeps a `ClientContexts` for client 0. Existing tests
  changed only by the new `context` field in struct literals: `cli.rs`
  (`parameters_are_only_accepted_as_json`,
  `actions_are_applied_unless_they_are_for_another_graph`) and those of `frontend.rs`.
- Guide: a line on `show --with`. Nothing stored changed shape (`SCHEMA_VERSION`).

### Step 5

- Spec: a section "Contexts" (after "Caching and persistence": inheritance, limits per
  context, shared results, what is per context or of the root only, priority, the
  actions and `Snapshot::contexts`, web clients, reload) and `show --with` in the
  table of commands. Architecture: contexts and instances in the engine, its parts,
  `ClientContexts` in the session, the actions with a context, followers of the root
  only. Whitepaper: §6.1 "Evaluation under a tree of assignments" (contexts,
  instances as restrictions of an assignment, a table of the running example,
  invalidation, wanted instances, priority) and a row of the summary. `AGENTS.md`: a
  bullet on contexts.
- Described as built where it differs from the plan: background contexts exist in the
  engine only (nothing makes one yet), a background instance waits while a run a
  foreground context wants is underway (not "ready or running"), the data digest of
  an instance is read with the context's values (tables of metadata), and demand is
  unioned in the session rather than in `web.rs`; the architecture said the latter.
