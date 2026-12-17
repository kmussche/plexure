// Plexure software architecture. Build with `just pdf`.
#set document(title: "Plexure software architecture")
#set page(paper: "a4", margin: (x: 2cm, top: 1.8cm, bottom: 1.6cm), numbering: "1")
#set text(size: 9.5pt)
#set par(justify: true, leading: 0.55em, spacing: 0.75em)
#set heading(numbering: "1.")
#show heading: set block(above: 1.1em, below: 0.55em)
#show heading.where(level: 1): set text(size: 11pt)
#show raw.where(block: true): set text(size: 7.8pt)
#show raw.where(block: true): block.with(fill: luma(246), inset: 6pt, radius: 2pt, width: 100%)
#show figure.caption: set text(size: 8.5pt)
#show figure: set block(spacing: 1em)

// A small drawing kit: coordinates in cm.
#let u = 1cm
#let bh = 0.9
#let unit(x, y, w, body, h: bh, fill: white) = place(dx: x * u, dy: y * u, box(
  width: w * u, height: h * u, radius: 2pt, stroke: 0.6pt, fill: fill,
  align(center + horizon, { set par(justify: false); text(size: 7.5pt, body) }),
))
#let frame(x, y, w, h, label) = {
  place(dx: x * u, dy: y * u, rect(width: w * u, height: h * u, radius: 3pt,
    stroke: (paint: luma(120), thickness: 0.6pt, dash: "dashed"), fill: luma(248)))
  place(dx: (x + 0.15) * u, dy: (y + 0.08) * u, text(size: 7pt, style: "italic", fill: luma(80), label))
}
#let head(x1, y1, x2, y2, paint) = {
  let (dx, dy) = (x2 - x1, y2 - y1)
  let l = calc.sqrt(dx * dx + dy * dy)
  let (ux, uy) = (dx / l, dy / l)
  let (hx, hy) = (x2 - 0.18 * ux, y2 - 0.18 * uy)
  place(polygon(fill: paint, stroke: none, (x2 * u, y2 * u),
    ((hx - 0.07 * uy) * u, (hy + 0.07 * ux) * u), ((hx + 0.07 * uy) * u, (hy - 0.07 * ux) * u)))
}
// An arrow from (x1, y1) to (x2, y2), with heads at both ends if `both`.
#let arrow(x1, y1, x2, y2, both: false, label: none, dx: 0.08, dy: -0.32, paint: black) = {
  place(line(start: (x1 * u, y1 * u), end: (x2 * u, y2 * u), stroke: 0.7pt + paint))
  head(x1, y1, x2, y2, paint)
  if both { head(x2, y2, x1, y1, paint) }
  if label != none {
    place(dx: ((x1 + x2) / 2 + dx) * u, dy: ((y1 + y2) / 2 + dy) * u, text(size: 6.5pt, label))
  }
}

#align(center)[
  #text(size: 15pt, weight: "bold")[Plexure software architecture] \
  #v(0.2em)
  #text(size: 9pt)[For engineers who will change the code. Where this note and the code differ, the code is right; `AGENTS.md` and `docs/specification.md` have the details, `docs/decisions/` the reasons.]
]

#block(inset: (x: 1.2cm))[
  #set text(size: 9pt)
  *Abstract.* Plexure runs a Python script as a parameterized compute graph and shows it in an egui UI, natively or in a browser. Python only runs the user's functions; everything else is Rust. This note describes how the code is cut: a frontend-independent core of pure state machines that perform no I/O (§3), a JSON-lines protocol to a Python worker process that keeps all large values (§4), a session that connects the two with threads and a mutex (§5), thin frontends behind one `Backend` trait (§6), and the same engine again in the browser for nodes computed by Pyodide (§7). §8–§10 cover storage, plugins and the build. The graph model itself (edge kinds, keys, conditionals) is the subject of the companion note, `docs/whitepaper.typ`.
]

#{
  show outline.entry: set block(spacing: 0.45em)
  set text(size: 9pt)
  outline(title: text(size: 11pt)[Contents], depth: 1)
}

= Overview

A user writes ordinary functions, decorated with `@plexure.node()` and `@plexure.bind(...)`, and runs `plexure ui script.py` or `plexure web script.py`. The decorators are implemented in Rust (`plexure-py`, a PyO3 module): importing the script builds a graph in Rust data structures. The `plexure` binary then imports the script in a child Python process, the _worker_, receives the graph from it, and decides which functions to call with which arguments. Results stay in the worker; the UI asks for the part it shows (a page of rows, one image, the children of one tree node). @processes shows the processes for both frontends.

#figure(
  box(width: 16cm, height: 5.0cm, {
    frame(0, 0, 4.4, 4.5, [browser tab (wasm)])
    unit(0.2, 0.45, 4.0, [`PlexureApp` + `ServerBackend`])
    unit(0.2, 1.85, 4.0, [`Follower`: an `Engine` for browser nodes])
    unit(0.2, 3.25, 4.0, [web worker: Pyodide, `_worker.py`])
    frame(5.3, 0, 5.4, 4.5, [`plexure ui | web | serve`])
    unit(5.5, 0.45, 2.4, [axum: `POST`s, SSE])
    unit(8.1, 0.45, 2.4, [eframe: `PlexureApp`])
    unit(5.5, 1.85, 5.0, [`Session`: `Engine` + worker per file])
    unit(5.5, 3.25, 5.0, [SQLite (results, UI state) · control socket])
    unit(12.0, 1.85, 3.9, [Python worker: script, \ node functions, results])
    unit(12.0, 3.25, 3.9, [`plexure start | set | show`])
    arrow(4.2, 0.9, 5.5, 0.9, both: true, label: [HTTP], dx: -0.28)
    arrow(2.2, 1.35, 2.2, 1.85, both: true)
    arrow(2.2, 2.75, 2.2, 3.25, both: true, label: [`postMessage`], dx: 0.1, dy: -0.12)
    arrow(6.7, 1.35, 6.7, 1.85, both: true)
    arrow(9.3, 1.35, 9.3, 1.85, both: true, label: [`Backend`], dx: 0.1, dy: -0.12)
    arrow(8.0, 2.75, 8.0, 3.25, both: true)
    arrow(10.5, 2.3, 12.0, 2.3, both: true, label: [JSON lines], dx: -0.5)
    arrow(12.0, 3.7, 10.5, 3.7, label: [Unix socket], dx: -0.55)
    arrow(2.2, 4.5, 2.2, 4.9, paint: luma(150))
    place(dx: 2.35 * u, dy: 4.55 * u, text(size: 6.5pt, fill: luma(90))[inputs of browser nodes: `POST /data`])
  }),
  kind: image,
  caption: [Processes and the main components in each. The native app (`plexure ui`) runs `PlexureApp` in the same process as the session and calls it directly; the web server (`plexure web`) serves the wasm build of the same app over HTTP. A headless `plexure serve` has neither, only the control socket.],
) <processes>

Three decisions shape the rest:

+ *Python runs only user code.* The graph, scheduling, caching, the database, the HTTP server and the UI are Rust. This keeps one implementation for native and web, and makes the logic testable without an interpreter.
+ *The logic is sans-I/O.* The engine, the browser follower and the parts of the web client that interpret server state are state machines that take inputs and emit requests. They own no threads, sockets, processes or clocks; drivers around them do.
+ *Values stay where they are made.* A data frame, image or figure lives in the worker that computed it, addressed by the _run id_ of that computation. Rust moves descriptions and the visible part, never whole results, except across the server/browser boundary of §7.

= Crates

The workspace is split so that frontend-independent logic sits in one crate and every frontend is thin (@crates). Optional parts are cargo features, on by default at the top crates and passed down to `plexure-ui` and `plexure-core`, whose workspace dependencies have `default-features = false`. CI checks both ways.

#figure(
  table(columns: (auto, auto, 1fr), stroke: 0.4pt + luma(160), inset: 3.5pt,
    table.header([*Crate*], [*Targets*], [*Role*]),
    [`plexure-core`], [all], [Graph, engine, protocol, cache keys, database model, snapshots, table/image/tree paging, command-line messages, browser follower, plugin registry. No I/O beyond what callers hand in; compiles to wasm.],
    [`plexure-ui`], [native, wasm], [`PlexureApp`: the egui UI, a docking layout of tabs. Talks only to `trait Backend`. Tested headless with `egui_kittest`.],
    [`plexure-cli`], [native], [The `plexure` binary: `Session`, the axum web server, the eframe app, SQLite (`results_db`, `state_db`), the control socket and its client.],
    [`plexure-web`], [wasm], [Entry point of the web page: `ServerBackend` (fetch + `EventSource`), the Pyodide web worker, IndexedDB store.],
    [`plexure-py`], [abi3 module], [PyO3 bindings: decorators build a `GraphBuilder` in a global; keeps the Python function objects and choice values beside it.],
    [`plexure-ext`], [all], [The only crate that lists plugins; has a feature per plugin and `register()`.],
    [`plexure-gstreamer`, `-imgui`], [all], [Plugins: a core part (model, `Plugin` impl) and a `ui` feature with their egui views.],
  ),
  caption: [The crates of `crates/`. The Python package `python/plexure/` holds the worker and the user-facing API around the native module.],
) <crates>

Dependencies point one way: frontends → `plexure-ui` → `plexure-core`, and `plexure-ext` → plugins → core. A nix check (`boundaries`) fails if `plexure-core`, `plexure-ui` or the generic Python modules name a plugin.

= The core: data and state machines

*Graph.* `GraphBuilder` is plain, serializable data being put together; `Graph` is its checked, immutable form. All validity rules live in `graph/builder.rs`, and `build` also computes an index (`graph/index.rs`: edges by both ends, topological order, parameter sets). Every relation between vertices is an `EdgeKind`, and what a kind means is answered by exhaustive matches in `graph/edges.rs` only (`carries_result`, `passes`, …), so adding a relation is a compiler-guided change. Traversals go through `Graph::reach(direction, kinds)`, not ad-hoc loops. Because a `Graph` never changes, it is cloned freely; conditional inputs are handled by producing a new graph (`Graph::choose`) with its own index, rather than by special cases in consumers. The worker sends the graph as JSON, and Rust builds and checks it again on receipt.

*Engine.* `plexure-core/src/engine.rs` decides what runs. Its interface is a set of inputs and one output queue:

```rust
impl Engine {
    // inputs: what the user did ...
    pub fn set_parameter(&mut self, key: ParamKey, text: Option<String>);
    pub fn set_demand(&mut self, demanded: &BTreeSet<String>);   // open views
    pub fn recompute(&mut self, node: NodeId);
    // ... and what the worker said
    pub fn done(&mut self, run: RunId, output: Output);
    pub fn failed(&mut self, run: RunId, failure: Failure);
    // output: what the worker is to do (Run, Load, Cancel, Forget, ...)
    pub fn take_requests(&mut self) -> Vec<Request>;
    // read side, for snapshots
    pub fn node_states(&self) -> &[NodeState];
    pub fn params(&self) -> Vec<Param>;
}
```

Every input ends in `schedule`, which walks the topological order once (per context, see below) and computes a `NodeState` per node (`Waiting`, `Pending`, `Running`, `Done`, `Failed`, `Idle`, `Blocked`, …). A node whose inputs are ready gets a fresh `RunId` and a `Request::Run` naming its arguments as `Arg`s: a parameter value as text, a choice index, or `Arg::Result { run }` for an upstream result. Results that become unreachable are released with `Request::Forget`. The engine also holds the in-memory cache index (`cache.rs`: which run holds the result for a `Key`, the node plus the values of its parameter set), looks up persisted results through a `Database` value from `database.rs`, and tracks progress, cancellation, selections and annotation drafts. A run that finishes after its inputs changed is _stale_: its result is discarded. Since the engine has no clock, durations of runs are added by the driver.

*The queue.* `schedule` does not start runs itself: `next_state` notes a node that is ready as pending and hands it, with its arguments, to the `Queue` part (`engine/queue.rs`: the cap, since when each waits, which confirmed calls wait), and `dispatch` then starts as many as there are places (`Engine::set_max_runs`; the session says 2, the browser's follower 1, a bare `Engine` has no limit, which is what the engine's own tests rely on). What counts are the unfinished runs of functions (`Runs::active`: stale ones and those asked to stop too, not loads of stored results, which are no run of a function). Only a lack of places makes the order matter, and then `ranked` sorts what is ready by (level, depth, the pass in which it became ready, node, context): the level is 0 for what is, or is upstream of, a node in a tab in front in the context (`Demand::visible`, set by `set_visible_in`), 1 for what the context has in view, 2 for the rest, 3 for a background context's; the depth is how many nodes lie between it and a source of the graph at the most. A hidden context of an override is ranked as the context it computes for. Contexts agreeing on an instance share the better of their ranks, and a run is started only once. Everything that ends a run (`done`, `failed`, `cancelled`, `lost`, `abandon`, a new worker) already calls `schedule`, which is what hands the freed place to the next in line; a pending instance is not settled, so each pass finds it again. A higher cap schedules again at once, a lower one stops nothing. Background contexts start nothing while a foreground run is underway, checked at `dispatch` too (`docs/decisions/0028`).

The engine's state is split into parts in `engine/`, each changed only through its own methods: `Params` (defaults, limits and recent values of the parameters, and the values of the root), `Contexts` (the contexts below the root, `contexts.rs`), `Chosen` (the graph in use of each choice of branches, `chosen.rs`), `Instances` (the states of what is computed, and what each context resolves every node to, `instances.rs`), `Runs` (unfinished runs and those which ended), `Demand` (what is in view and what is in a tab in front, in each context, and which nodes keep their displays), `Queue` (the cap on runs underway and the order in which ready runs wait, `queue.rs`), `Memory` (results kept by `cache=True`), `Stored` (the database: stored results, what queries of them get, digests) and `Metadata` (tables of metadata, drafts and what can be taken back; private to `annotating.rs`). A part never calls the engine: what it needs it is given, what it would do to the rest (requests, warnings, nodes to compute again) it returns. `Engine` itself keeps the graph as given and the selections of the main context, and coordinates the parts in `schedule`, `done`, `failed`, `let_go`, `invalidate_in` and `recompute_in`.

*Contexts and instances.* One engine computes a file under several sets of values at once. The values come from a tree of _contexts_: the root (`ROOT`, id 0) sets nothing once the session has made scopes (it keeps the defaults and limits, and resolves nothing); a context below it sets some parameters (`set_context(id, parent, values, priority, confirmed)`) and inherits the rest (the tree of scopes gives each top-level scope copies of the defaults as values of its own, `ScopeTree::copy_defaults` whenever the session publishes), and the _main_ context (`set_main`: a bare engine's is the root) computes every node not on demand and is what the methods without a context mean. Every input that concerns values or nodes has a variant naming the context (`set_parameter_in`, `unset_parameter`, `select_row_in`, `recompute_in`, `confirm_in`, `resume_in`, `set_demand_in`); the methods without one mean the main context, and the read side is `node_states_in`, `params_in` and `graph_in`. Underneath, what is computed is an `Instance`: a node with the `Key` of its parameter set under the branches in use plus the digests of the data it queries, i.e. the values its result depends on. Each context _resolves_ every node in the topological order of its own graph to `Resolved::Is(instance)`, `Missing(params)` or `Deciding(node)` (a decision it waits for); the choice of branches comes from the context's values and the decisions done there, and `Chosen` makes one graph per distinct choice (`Graph::choose_with`), shared by the contexts making it and dropped with the last of them. States are kept per instance, so contexts agreeing on a node's values share its run, result, ticket of confirmation and Recompute; a node that is no instance in a context has a state of that context's own. There is a state only for instances some context resolves to: when a context's values change (`let_go`, compared in every context below, `release_changed`) or it is dropped, an instance nobody else resolves to loses its state, a run of it is stale and a result forgotten unless `cache.rs` keeps the run, whereas `invalidate_in` drops a result that is outdated itself (Recompute, the theme, new data) for every context resolving to it. Debug display (kept per context, which the session sets for each scope and tab from the tree of scopes: a node's display holds below the scope it is turned on in) is marked in the instance as the debugged nodes among the node and what it takes its results from (`debug`), and the main context's instances of browser nodes in a server by `browser`, so they are not shared with contexts which differ in either; the displays themselves are kept per context and node, and contexts sharing a run share its display.

Four parties make contexts, and the engine treats them alike: frontends (the tabs of a UI and `plexure show --with`; ids from 1, mapped per client, §5), the session (the scopes, ids from `FIRST_SCOPE_CONTEXT`, $2^30$, and job combinations, ids from `FIRST_SESSION_CONTEXT`, $2^31$, §5) and the engine itself (hidden contexts for overrides, ids from `FIRST_HIDDEN_CONTEXT`, $3 dot 2^30$, below). They nest: a hidden context is below the context of the node that needs it, whichever made that one. A context per party, rather than an engine per context or copies of nodes, is what lets them share results (`docs/decisions/0009`).

`schedule` goes over the contexts with `schedule_in`: the main context first, then the other foreground ones, then the background ones (`Priority`), each over its own graph and order. Outside the main context only what the context demands, and what that needs, is _wanted_; an instance given a state earlier in the pass keeps it unless a later context does more with it (one which does not need it does not make it idle). A background context starts a ready instance only while `foreground_busy()` is false, that is while no run a foreground context wants is underway; a run started is never cancelled for priority. A context's values are checked against limits of its own: those that its instances of parameter-defining nodes returned (`Context::limits`, `unused`), until then the parent's (`Engine::param_state`).

*Overrides.* An input bound with `override(node, p=v)` (`Input::overrides`, an `EdgeKind::Override` edge) takes its source from a _hidden_ context: `schedule_in` asks `Engine::overriding` which sets of overrides the nodes it needs have, and for each makes or keeps a child (`Context::overrides`, ids from `FIRST_HIDDEN_CONTEXT`, $3 dot 2^30$) setting those values, with the sources of such inputs in view and the parent's priority and confirmed nodes, and schedules it at once, before its own nodes, so that `next_state` finds the source's state there (`Contexts::hidden`). The source is an ordinary instance of that context, so it is shared with every other context agreeing on its values: the override adds no key of its own. A hidden context goes when nothing in its parent needs it any more, with its parent, and on `set_graph`; it is in no snapshot and refuses actions, runs in it are attributed to the nearest visible context, `confirm_in` and `resume_in` look below, and `let_go`/`invalidate_in` of its instances also release what took them in the context above (`overriding_above`). The index computes parameter sets through an Override edge with the overridden values fixed (`parameters_under`: a condition overridden chooses its branch), less those parameters; `check_overrides` in the builder refuses what that could not see.

*Driver.* `driver.rs` connects one `Engine` to one worker, purely: it notes when runs start, keeps the queries waiting for an answer (matched by id, failed when the worker goes), hands `Done`, `Failed`, `Progress` and the rest of what a worker says to the engine, turns answers into `Answer`s for the caller to deliver, and keeps the texts the worker gave for metadata records. It leaves loading, logs and a worker's exit to its caller, who handles them differently. The session and the browser follower both go through it, so a fix of how events reach an engine is made once. Time is the caller's own clock in seconds; the driver only takes differences.

The same pattern recurs where state is subtle: `Follower` (`browser.rs`) for browser nodes, `Connection` for what a web page knows of its server (snapshots arrive out of order), `interact.rs` for merging events of interactive plots, `annotations.rs` for records and drafts, and `command.rs` for the command line. Each is tested by feeding inputs and asserting on outputs, with no processes involved.

*Snapshots.* `Snapshot` (`state.rs`) is everything a UI shows of a session at one moment: graph, parameters, node states, runs underway, selections, warnings, and a `revision` that increases on every change. It also lists the calls waiting to be confirmed, of hidden contexts too, and what is still to start; times in it and in the logs are instants, written by whoever shows them. It is `Serialize`, cheap enough to send whole, and the only state a UI receives; large values are fetched separately by queries (§4).

= The worker protocol

`plexure-core/src/protocol.rs` defines the messages between Rust and `python/plexure/_worker.py`: one JSON object per line, requests on the worker's stdin and events on its stdout. An event may announce a length of raw bytes that follows its line (`Event::bytes_following`), used for image pixels and plot frames, so binary data is not base64-encoded. The worker starts each run on a thread of its own and stays responsive to queries meanwhile.

#table(columns: (auto, 1fr), stroke: 0.4pt + luma(160), inset: 3.5pt,
  table.header([*Requests (Rust → Python)*], [*Events (Python → Rust)*]),
  [`Run`, `Load` (a stored result), `Cancel`, `Forget`, `Alias`, `Underway { id }`, `Diagnose { id }`], [`Loaded { graph, jobs, … }`, `LoadError`, `Done { run, output }`, `Failed`, `Cancelled`, `Progress`, `Debug`, `Log`, `Underway { id, runs }`, `Diagnosed { id, runs, report }`],
  [`Page`, `Row`, `Image`, `Interact`, `Value`, `Describe`, `Export`, `Import`, `Plugin`], [the answers: `Page`, `Row`, `Image`, `Frame`, `Value`, `Described`, `Export`, `Plugin`, matched by `id`],
)

A run can only be lost where messages can: the `Driver` keeps the runs it handed to the worker and, every `UNDERWAY_EVERY` seconds while there are some (from the `now` it is given, so it stays pure), adds `Request::Underway { id }`; the worker answers with the runs it received and has not yet reported done, failed or cancelled (`_worker.py`, `Worker.underway`; the answer is written after every event which ended a run, so it cannot miss one which is out). A run in the set which was sent before the question and is not in the answer is `Engine::lost`: it ends as `Outcome::Lost` and is scheduled again. The worker also sends `Failed` for anything which goes wrong around a call and refuses to write a line the server could not read (NaN), so that no run ends without an event. For a run which does not end there is `plexure diagnose` (`session/diagnose.rs`, also a button of the Runs view): the engine as `Driver::diagnose` tells it, with the last messages, and the stacks of each worker (`Request::Diagnose`, answered by the thread which reads requests). A worker which does not answer is sent `SIGUSR1`, which its `faulthandler` turns into stacks on stderr, of which the session keeps the last. Pyodide answers the same way; the `Follower` tells its driver when it hands a run to the web worker (`Driver::sent_now`), as it queues them.

`Output` describes a result rather than containing it: a short text, the shape of a data frame (`TableInfo`), the size of an image, the top of a tree, or a stored value to persist. To show 50 rows the UI sends a `PageQuery` for run $r$ and rows $a..b$; the worker slices the frame it holds under $r$. Rust does the formatting where it can (`image.rs` applies `vmin`/`vmax` to raw values, `table.rs` formats cells), which keeps the Python side small and makes the UI's behaviour testable in Rust. Optional Python libraries (Polars, numpy, Pillow, matplotlib, pydantic) are detected in the worker and never imported by Plexure itself.

Run ids are `u64`s that never repeat within a session, distinct between engines, and above `FIRST_BROWSER_RUN` = $2^48$ for browsers. UI caches are keyed by run id and treat what they hold as immutable, so no invalidation protocol is needed between UI and engine: a new result is a new run.

= The session

`plexure-cli/src/session.rs` connects engines to worker processes and is shared by every frontend that runs in the `plexure` process. `Session` is a cloneable handle to `Arc<Inner>`, which holds `Mutex<State>`, a `Condvar` and two `tokio::sync::watch` senders (snapshot revisions, log changes). `State` keeps a `Computed` (a `Driver`, worker, graph version, database path) for the file shown, `parked` ones for other files opened before, and `retiring` ones whose workers are being replaced.

Each worker has three threads: a writer draining an `mpsc` channel of `Request`s into stdin, so the session never blocks on a pipe; a reader parsing events from stdout; and one forwarding stderr. The reader holds a `Weak<Inner>`, so dropping the last `Session` handle drops the workers, whose `Drop` kills the child. Everything else happens under the lock in short critical sections:

```rust
// Condensed from session.rs: what the reader thread does with one line.
let event: Event = serde_json::from_str(&line)?;        // + trailing bytes, if any
let mut state = inner.lock();
match computed.driver.event(event, state.now()) {
    Handled::Changed => {}                                   // publish below
    Handled::Answer { answer, token, changed } => token(answer), // + publish if changed
    Handled::Nothing | Handled::Unhandled(_) => return,       // Loaded, Log: handled here
}
inner.publish(&mut state);   // for each Computed: driver.take_requests(now) -> writer;
                             // revision += 1; notify watch subscribers and the UI
```

Queries for pages, images or values take a reply closure; the session gives it to the worker's driver as the token of the query, which sends the request under a fresh id and returns the closure with the answer, to be called from the reader thread when that arrives. Frontends turn that into a channel (native) or a future (axum).

*Named workers.* A node may name a worker (`Node::worker`); `Computed` then has one process per name besides the main one, started when a run is first for it. The engine does not know which process computes what: the `Driver` routes what it asks through `plexure-core/src/lanes.rs` (pure), which keeps the worker of every run, sends queries, `Forget` and `Cancel` there, and holds back a run which takes a result of another worker until that was answered to `Export` and given to its own with `Import`, the requests made for browser nodes. A named worker which exits is `Engine::named_worker_lost`: its nodes fail, the rest goes on. A plugin query goes to the worker of the `run` in its payload.

*Reloading* starts a new worker beside the old one. It is usually one that was waiting: after a load the session keeps a spare (`State::spare`, `python -m plexure._worker --spare`), told by `Request::Prepare` to import the installed modules `Event::Loaded::preload` named, and by `Request::Begin` to import the file; `_spare.py` decides what may be imported ahead and when the process has to replace itself by a fresh one instead. Only when it reports `Loaded` does it replace the old one: runs that can be cancelled get `RELOAD_GRACE` to stop, the new graph is handed to the engine with the parameter values carried over, and the old worker moves to `retiring`. Before the graph is replaced, what the memory cache holds for the new one too (`Engine::kept_for`: same code versions and wiring upstream, `database::lineage`) is exported by the old worker and given to the new one with `Adopt`, which makes its tables and images as a run would (`Session::hand_over`, at most `HANDOVER_GRACE`); the engine puts it back into its cache when the graph is set (`carry_over`). If the import fails, the error is shown and the previous graph keeps working: the graph is built before anything is stopped, and a load which is abandoned while the runs wind down (another file shown, a newer load) ends the winding (`Engine::reload_abandoned`), so that the old worker goes on computing what was held back. The engine tells itself that the worker has changed with `Engine::worker_replaced` (`set_graph_with` does it; the browser's `Follower` makes an engine of its own per worker): runs know their worker (`Active::worker`), and what was underway for the old one is ended as interrupted and scheduled again. Watching the file for changes is a timer thread of the backend, not something the UI frame loop polls, because the UI idles at one frame per second.

*Contexts of clients.* What a UI or the command line calls a context is its own: `ClientContexts` (`plexure-core/src/contexts.rs`, pure, one per file the session keeps, in `Computed`) maps a client's ids to the engine's, given from 1 up and never reused, and keeps who made each context and what it has in view; the values stay in the engine. Ids from `FIRST_SESSION_CONTEXT` ($2^31$) up are left for contexts the session makes itself. The web server only passes on the client (`/events?client=`, `ActionRequest::client`) and asks `Session::snapshot_for(client)`, whose `Snapshot::contexts` has that client's contexts and no other's; the native app is client 0. A client makes contexts only while its event stream is open, and `Session::leave` drops them in every file when its last stream ends. On a reload `ClientContexts::set_graph` takes the place of `Engine::set_graph`: it reads each context's values by parameter identity (label and type) before and sets them again afterwards, parents first, dropping a context whose parameter is gone. `plexure show --with` is such a context of the command line (`open_context`, `wait_for_context`, `close_context`), dropped once the result was fetched. The UI makes one for every open table, image or value tab (`plexure-ui/src/tab_values.rs`): a tab is a leaf scope, a context below the selected scope or, once pinned, the one it is pinned to (`plexure-ui/src/scopes.rs` has the UI's side of the tree: which scope the inputs show, the tree of scopes in the Scopes section of the Control tab, `Move to scope…` of a tab), which sets nothing; what is done in a tab names its scope's context instead (`PlexureApp::acting_context`, `docs/decisions/0054`). Values of a tab's own are a scope: the session makes one (`UiAction::MakeScope`, `ScopeTree::make`, with the UI's request in `ScopeSnapshot::made` for the UI to find it) and deletes it once no UI holds it (`UiAction::UseScopes`, `ScopeTree::use_scopes`; the holders are kept with the scopes, by an id each UI keeps in its stored state). Each frame `PlexureApp::sync_contexts` works out the contexts the tabs need and sends only what differs from what it told before (`SetContext` parents first, then `Demand` there, `DropContext` for those no tab needs), so closing a tab, moving it, a reload, a restart or a reconnection need no code of their own; the scopes themselves are the session's (below). The web page posts such actions one after the other (`UiAction::in_context`), as the server must have a context before what is done in it. Metadata is edited from the context of a tab, which gives the key values of the records (`UiAction::Annotate { context }`; the records and drafts stay one set per table). A plot's `InteractQuery` names its context too: `Session::query_for(client, …)` (`/query?client=` on the web) maps it, so that what callbacks set lands there.

*Scopes of the session.* The session, not a UI, owns the named sets of values: `ScopeTree` (`plexure-core/src/scopes.rs`, pure but for `apply` and `pull`, which talk to an `Engine`) is a tree of scopes with any number of top-level ones, each with the values it sets by parameter identity, and `Computed` keeps one per file. Every scope is a context of the engine with an id of its own (`FIRST_SCOPE_CONTEXT`, $2^30$, plus the scope's id), below that of its parent, the top-level ones below the engine's root, which then sets nothing and computes nothing: what computes every node not on demand is the _main_ context (`Engine::set_main`), the scope `Default` made when the file is loaded. Every change of the tree goes through `Computed::edit_scopes`: the values the engine holds (typed, selected, set by a plot) are pulled into the tree, the tree is edited, and `apply` makes the contexts what it says, so the engine looks values up through the tree of contexts and Plexure's own lookup (`ScopeTree::lookup`) is only for the tree itself. A scope is saved as part of one document per script in the table `plexure_scopes` of the results database, next to `plexure_jobs`, whenever it differs from what the database has. Clients name a scope by the id of its context, so the actions that take a `context` and `SetContext`'s parent work on scopes, and tabs and command line contexts hang below them; deleting a scope moves the client contexts below it up before its context goes (`ClientContexts::reparent`). The state of every scope is in `Snapshot::scopes`, the same for every UI.

*Libraries of nodes.* What a library is exists only in the binding (`plexure-py/src/library.rs`): the graph knows nodes, unique names and `Binding::Unconnected`. A `@node()` of a module marked by `library()` yields a `Node` which only holds its declaration (the function and what the decorators said). `with_inputs` derives the declarations upstream with the connections made and then registers them in order, each like a decorated function, replacing references to declarations with the nodes made. A record of (declaration, what it takes) lets uses share nodes. A node with an unconnected input is switched off by the engine like a disabled one.

*Journal.* A note (`plexure-core/src/journal.rs`) is Markdown with a node's name and the values upstream of it by parameter identity, captured by the UI; `Note::restore` says what of it a graph can still have. The session only keeps them (`plexure_notes` in the results database) and answers `UiQuery::Journal`, which also changes them, so a failed write is told to whoever wrote it. Opening a note is `MakeScope` with its values and a tab pinned to the scope, as "Pin values".

*Disabled nodes.* Which nodes the user disabled is a set of names per file, held by the engine (`Engine::set_disabled_nodes`) and kept by the session in the table `plexure_disabled` of the results database, loaded before the graph is set so that nothing of them runs. `Engine::switched_off` (`engine/disabled.rs`) follows the branches in use of each context and `schedule_in` gives what it finds the state `Disabled` before anything is looked up, so the rest of the engine sees a node which is merely not there. Browsers are told the names with the snapshot.

*Jobs.* A job (`plexure-core/src/job.rs`, pure) names its targets, the `confirm` nodes it may run and its axes by name, and by label and type, so that it survives reloads and can be saved; `Job::resolve` finds them in a graph and lists the combinations. `Jobs`, one per file the session keeps (in `Computed`), runs them in the engine: each combination is a `Priority::Background` context from `FIRST_SESSION_CONTEXT` up, below the context of the job's scope (`Job::scope`; the main context without one) and setting only its axes (and, for a job run once, the values its scope had when it started, `Jobs::keep_values`), with the included nodes `confirmed` and the targets in view, dropped once the targets settled. `Jobs::advance` runs in `publish` after every change: it notes what settled and, for the file shown, starts at most `parallel` combinations per job and none while `foreground_busy()`; so the engine's priority keeps a combination's computations from starting meanwhile, and the session keeps new combinations from starting. Automatic jobs go over their combinations again after a reload (`Jobs::set_graph`, after `ClientContexts::set_graph`), when the engine's `Flushes` change for what they compute (Recompute, Clear) and when the values in effect in their scope change (`Jobs::scopes_changed`, given the tree `Computed::keep_scopes` has just pulled from the engine, before the jobs advance); a scope a job uses cannot be deleted (`Jobs::using` gives `ScopeTree::delete` the titles); the session keeps them in the `plexure_jobs` table of the file's results database (`results_db::save_job`, loaded when the file is first shown), so the command line and every UI share them. Runs remember the context that started them, so the Runs view can name the job and combination. A file may declare jobs itself (`plexure.job`): the worker reports them with `Loaded` (`CodeJob`: a `Job` and the problems the binding found), and `Jobs::set_code` replaces the jobs of the code by name on every load, keeping the progress of one whose definition did not change; they are never stored, wait idle until `Jobs::run` unless automatic, and `SaveJob`/`DeleteJob` refuse them. A job may also have _exports_: when the targets of a combination are done, `Jobs::advance` turns each export into an `ExportTask` (a run, the image's info unless it is a table, and the rendered path) and keeps the combination's context, and with it the results, until the session answers with `Jobs::exported`. The session hands tasks to a thread of its own (`Inner::send_exports`), which asks the worker for the picture like a tab does and encodes it (the file of a table the worker writes itself), writes the file (`plexure-cli/src/export.rs`), leaving files which are as they would be alone, and below the root for clients who may not leave it; a file which exists with other bytes is not replaced but handed back (`Held`, with its bytes) for `Jobs` to keep as pending until the user confirms or discards it (`UiAction::ConfirmExports`/`DiscardExports`); so jobs stay pure and the disk is the session's.

*Control socket.* Each process holding a session serves a Unix socket (`control.rs`, one JSON line each way, messages in `command.rs`); `plexure start|set|show|stop` find the right process by asking each socket which file it shows. A command never switches the file a UI shows, and `stop` never ends a UI.

= Frontends

`PlexureApp` (`plexure-ui`) is an immediate-mode egui app that renders the latest `Snapshot` and turns user actions into calls on `Box<dyn Backend>`. The trait is the whole contract between UI and frontend, and small: `send` takes a `UiAction` (what the user did: set a parameter, recompute, report what is in view; the outcome comes back as a snapshot), `ask` takes a `UiQuery` (rows of a data frame, an image, a plugin's answer, a directory listing; every query is answered exactly once), `poll` returns a new snapshot if there is one and `poll_replies` the `UiReply`s which arrived since the last frame; `copy_table` puts HTML and text on the clipboard, which `egui` cannot (`arboard` natively, the Clipboard API on the web), and `poll_copied` says whether it worked; the vocabulary is in `plexure-core/src/frontend.rs`, and logs and runs are streams with `poll_logs`/`poll_runs`. Tables are drawn by one widget (`table_widget.rs`: header, fitted and dragged widths, sort arrows, menus of columns, floats and times, scrolling by row number) over a trait for rows, `Rows`, which the pages of a data frame (`table_view.rs`) and the rows in memory of the Statistics tab implement; what a click on a row does is the tab's. The graph's boxes are placed by a pure layered layout (`layout/sugiyama.rs`: layers, dummy points for long edges, sweeps against crossings, then coordinates) around the places kept per file (`PlexureApp::placed`). Panels and tabs are an `egui_dock` layout; the `open` flags of the views are the truth, and `sync_dock` makes the tabs match them. What survives a restart is decided in `persist.rs` and kept by a `Store` per frontend (SQLite on a thread of its own natively, IndexedDB on the web); `SCHEMA_VERSION` is bumped whenever stored shapes change, and old versions are discarded, all but the entry of the settings, which the stores keep and the UI reads field by field.

- *Native* (`plexure-cli/src/ui.rs`): the backend holds a `Session` and calls it directly; `poll` compares revisions and takes a snapshot under the lock. The session's change callback requests a repaint.
- *Web* (`plexure-cli/src/web.rs` and `plexure-web`): the server is axum on tokio; `/events` is a server-sent event stream that sends a whole snapshot after each revision (throttled to 20 ms), plus streams of log and run records. Actions are `POST /action` (an `ActionRequest` with JSON) and queries `POST /query`; images, frames and plugin replies are binary and frames gzipped. `Session::apply` and `Session::query` take what arrives. The wasm `ServerBackend` keeps a `Connection` and serves the same trait. The bundle is embedded into the binary at compile time (`build.rs`, `rust-embed`).

Actions about values or nodes (`SetParameter`, `SelectRow`, `Recompute`, `Resume`, `Confirm`, `Demand`) carry a `context`, the main scope (`0`) when it is left out of the JSON, so clients that know nothing of contexts act on the main scope; `SetContext`, `DropContext` and `UnsetParameter` make, drop and change a client's own contexts. The UI never decides computation: e.g. which lazy nodes run, and which run first, is the engine's answer to the set of tabs the UI reports open and in front (`UiAction::Demand`, `nodes` and `visible`), which the session unions over clients; how many run at once is `UiAction::SetMaxRuns` or `--max-runs`, and the session keeps the choice for every file it keeps. Hence any number of browser tabs and the command line can watch one session consistently.

= Browser nodes

Nodes marked `browser=True` run in Pyodide in each browser tab, so that interactive work does not round-trip to the server. The graph builder only lets browser nodes take from browser nodes, so data flows server → browser only. The server's engine runs with `Place::Server` and marks browser nodes `NodeState::Browser`; the page's `Follower` holds a `Driver` (an `Engine` with `Place::Browser`) per web worker, follows the server's snapshots (states and results of server nodes) and emits `Action`s: start or stop a web worker, send it a `Request`, or fetch the encoded result of a server run (`POST /data`, `_codec.py`). The web worker (`pyodide_worker.js`) runs the very same `_worker.py` through `_browser.py`, speaking the same protocol; as Pyodide has no threads, runs there cannot be cancelled. Followers follow the main scope only: in contexts below it the server's engine computes browser nodes itself (`Engine::owns_in`). Because the follower is pure core code, its interplay with the server is unit-tested without a browser; Playwright tests (`tests/e2e`) cover the integration. The Pyodide distribution is not shipped: the wheel carries Plexure built for Emscripten and pins (`nix/pyodide.json`) from which `plexure pyodide fetch` assembles the rest in the user's cache.

= Storage

Two SQLite databases, both written only by Rust (`rusqlite`, bundled):

- *Results* of `persist` nodes (`results_db.rs`). `database.rs` (pure) decides table names, columns (one per parameter of the node's parameter set), a fingerprint of the graph upstream (with `version="auto"` the row has a digest of code and wiring instead, `auto_version`), which paths a row may name, and why persistence is off. The engine looks results up while scheduling and asks the worker to `Load` one; the worker serializes values to the files or bytes a `Request::Run::store` names (`_store.py`). Rust owns rows and files and is the only one that deletes. The same file keeps metadata tables with drafts and recent parameter values. Layout changes bump `FORMAT` (`METADATA_FORMAT` for metadata, which is never dropped or rewritten silently: `plexure metadata migrate|archive`).
- *UI state* (`state_db.rs`), see §6.

The in-memory `cache=True` keeps results in the worker under their run; the engine (`cache.rs`) alone decides which keys find them and which runs the worker may `Forget`.

= Plugins

Optional integrations (GStreamer pipelines, Dear ImGui views) live in crates and Python packages of their own, and the core names none of them. `plexure-core/src/plugin.rs` has a `Plugin` trait (which return annotations it claims, how `plexure show` renders its results) and a process-wide registry filled by `plexure_ext::register()` at start-up. Traffic is one opaque envelope through every layer: `Request::Plugin`/`Event::Plugin` to the worker, `UiQuery::Plugin` (`Backend::ask`, answered through `poll_replies`) in the UI, `POST /query` on the web. A plugin's egui half implements `UiPlugin` and is lent a narrow `Host`, so `PlexureApp` has no field for any plugin. On the Python side, `_plugin.py` imports `plexure/ext/NAME` only when a node is shown with it. Disabling a feature turns the claimed annotations into unsupported outputs, and `clippy-no-features` keeps that build compiling.

= Build, test and CI

Everything builds with Nix flakes (Blueprint, Crane); the toolchain is pinned, builds are offline, and `Cargo.lock` is committed. Shipped artifacts (`plexure`, `plexure-web`, a manylinux wheel built with maturin and zig that bundles the binary) use fat LTO; local builds do not. `just` has recipes for incremental work (`build-py`, `build-web`, `build-pyodide`, `run`, `pdf`). CI runs `nix flake check`, whose checks are:

#table(columns: (auto, 1fr), stroke: 0.4pt + luma(160), inset: 3.5pt,
  [Rust], [`clippy` (with and without default features, and for wasm), `cargo-test` (core state machines, session against a real worker, headless UI with `egui_kittest`), `boundaries`],
  [Python], [`pytest` (library and the examples in the user guide), `ruff`, `basedpyright` (also on code in the guide)],
  [Integration], [`examples` (every example through `plexure web`), `wheel` (offline install and test), `e2e` (Playwright), `vm` (NixOS VM tests)],
)

= Where to look

#table(columns: (auto, 1fr), stroke: 0.4pt + luma(160), inset: 3.5pt,
  table.header([*To change …*], [*Start at*]),
  [a relation between nodes], [`graph/edges.rs` (`EdgeKind`), `graph/builder.rs`, then the binding in `plexure-py`],
  [what runs when], [`engine.rs`: `schedule`, `dispatch`, `next_state`, `needed`, `key`; `engine/queue.rs`; `engine/stored.rs` and `engine/memory.rs` for where results come from],
  [contexts], [`engine.rs`: `set_context`, `schedule_in`, `let_go`; `engine/instances.rs`, `chosen.rs`, `contexts.rs`; `contexts.rs` (`ClientContexts`) in the session],
  [jobs], [`job.rs` (`Job`, `Jobs`), `Inner::publish` and `Session::job_command` in `session.rs`, `jobs_view.rs` in the UI],
  [a message to Python], [`protocol.rs` and `_worker.py`, both sides in one change],
  [what the UI sees], [`state.rs` (`Snapshot`), then `session.rs` and the `Backend` impls in `ui.rs` and `plexure-web`],
  [a new action or query of the UI], [a variant of `UiAction` or `UiQuery` (`frontend.rs`), its arm in `Session::apply` or `Session::query`, and in `ServerBackend` and the test `Mock` where it needs more than being posted],
  [persistence], [`database.rs` (pure decisions), `results_db.rs` (SQLite), `_store.py`],
  [browser nodes], [`browser.rs` (`Follower`), `pyodide_worker.js`, `_browser.py`],
  [an optional integration], [a new plugin crate, listed in `plexure-ext`; `docs/plugins.md`],
  [why something is as it is], [`docs/decisions/` (one record per decision, with the alternatives turned down); `docs/plans/README.md` for how planned features are built],
)
