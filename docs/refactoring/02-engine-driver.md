# Plan 2: one driver connecting an engine to a worker

Read `README.md` in this folder first. Do this **after plan 1**: the driver's
answers use plan 1's `Reply`.

## Goal

Two places connect an `Engine` to a worker of the protocol, and each has its
own copy of the same logic:

| Concern | Server: `crates/plexure-cli/src/session.rs` | Browser: `crates/plexure-core/src/browser.rs` |
| --- | --- | --- |
| Engine + worker pair | `Computed` (l. 59) | `Following` (l. 112) |
| When runs started | `Computed::started: HashMap<u64, (Instant, String)>` | `Following::started: HashMap<RunId, f64>` |
| Requests out, noting starts | `Computed::send` (l. 153) | `Follower::pump` (l. 676) |
| Ended runs → `RunRecord` | `Computed::ended` (l. 135) | `fn ended` (l. 144) |
| Queries awaiting answers | `State::queries` + `enum Query` (l. 240) | `Follower::queries` + `enum Query` (l. 104) |
| Matching answers to queries, failing them | `Query::request`, `Query::fail`, `State::drop_queries` | `Follower::ask`, `fail`, `drop_queries` |
| Events → engine | `Inner::event` (l. 1737–1937) and `retired` | `Follower::receive` (l. 472–569) |
| `running` for the snapshot | `Session::snapshot` (l. 1532) | `Follower::snapshot` (l. 802) |

Since the two copies match nearly arm for arm, they can drift apart: a fix to
one may be missed in the other. The session's copy can only be tested against
a real Python worker.

After this plan, a pure `Driver` in `plexure-core` owns the engine and
everything it takes to talk to *one* worker: queries, run times, events, and the
texts of metadata records. `Session` keeps only what is about processes,
threads, the lock, files (shown, parked, loading, retiring), logs and
subscribers. `Follower` keeps only what is specific to Pyodide: the
interpreter's state, one run at a time, fetching server results, workers by
generation, and the spare. Most of the event logic then gets unit tests without
a process.

## Scope

- No change to the worker protocol, `Engine`'s public API, snapshots or anything
  the user sees, apart from the fix of step 0 below.
- Loading (`Event::Loaded`, `LoadError`), logs (`Event::Log`) and a worker's exit
  stay with the callers, because they handle them differently. The driver hands
  such events back unhandled.
- One deliberate behaviour change, step 0: **a browser node that a plugin shows
  now fails the import**, as one with `select` or `setter` does already. The
  user agreed to this fix. Background:
  - The session applies what a plot's callbacks set (`Frame::set`,
    `engine.set_by_plot`, `session.rs:1866`). The follower drops it
    (`browser.rs:555`), and it also ignores plugin events (`browser.rs:566`).
  - For ordinary setters that is harmless: `check_browser`
    (`graph/builder.rs:498`) refuses `EdgeKind::Setter` and `Select` on browser
    nodes ("Restrictions" in `docs/specification.md`).
  - But the setters of a node whose view is a plugin's (an `ImGui` view) are
    `EdgeKind::Feedback` (`graph/edges.rs:335`), which `check_browser` lets
    through. Plugin views themselves are not refused either, although browsers
    run no plugins (`docs/plugins.md`, "Open points").
  - So such a node imports fine and then fails in the browser in ways nobody
    tested. Browser nodes have seen little use so far, which is how this went
    unnoticed.

  With the import refusing it, no browser frame can carry `set`. The driver can
  then treat frames the same way for both.

## Target design: `crates/plexure-core/src/driver.rs` (new)

A sketch; adjust names to the code base.

```rust
/// An engine and the queries, run times and record texts of the worker it
/// computes with. Pure: the caller sends the requests and delivers the
/// replies. `T` is what the caller needs to deliver a reply (the session: a
/// callback; the follower: `()`).
pub struct Driver<T> {
    engine: Engine,
    /// When the runs underway started, in the caller's seconds.
    started: HashMap<RunId, f64>,
    queries: HashMap<u64, Pending<T>>,
    next_query: u64,
    /// What `str()` says of records, by table and key (`Computed::texts`).
    texts: HashMap<(usize, String), String>,
    /// Asked about already (`Computed::described`).
    described: HashSet<(usize, String)>,
}

/// A query to the worker that awaits its answer.
enum Pending<T> {
    /// For whoever asked: answered with a `Reply` (plan 1).
    Reply(Query, T),          // only Page, Image, Frame, Value, Plugin
    /// A plugin's payload for one file, part of a `Query::PluginAll`
    /// (today `session::Query::PluginFile`).
    PluginFile(PluginQuery, T),
    /// The encoded result of a run, for a browser (`POST /data`).
    Export(RunId, T),
    /// A selected row: answered to the engine (`Engine::select_row`).
    Row(RowQuery),
    /// What `str()` says of records: kept in `texts`.
    Describe(usize, Vec<Describe>),
}

/// What an answer is, for the caller to deliver.
pub enum Answer {
    Reply(Reply),
    PluginFile(Result<serde_json::Value, String>),
    Export(DataReply),
}

/// What the driver made of an event.
pub enum Handled<T> {
    /// The engine changed: publish a new snapshot.
    Changed,
    /// An answer to deliver; `changed` if the engine changed too
    /// (a frame whose callbacks set parameters).
    Answer { answer: Answer, token: T, changed: bool },
    /// Nothing to do: an answer nobody waits for any more.
    Nothing,
    /// Not the driver's: `Loaded`, `LoadError`, `Log`.
    Unhandled(Event),
}

impl<T> Driver<T> {
    pub fn new(engine: Engine) -> Self;
    pub fn engine(&self) -> &Engine;
    pub fn engine_mut(&mut self) -> &mut Engine;

    /// What the worker is to be sent; notes when runs start (`now` in seconds).
    pub fn take_requests(&mut self, now: f64) -> Vec<Request>;
    /// Asks the worker: `send` tries to deliver the request. If it cannot, the
    /// failure is returned for the caller to deliver right away.
    pub fn ask(&mut self, query: Query, token: T, send: impl FnOnce(Request) -> bool) -> Option<(Answer, T)>;
    pub fn ask_plugin_file(&mut self, query: PluginQuery, token: T, send: …) -> Option<(Answer, T)>;
    pub fn ask_export(&mut self, run: RunId, token: T, send: …) -> Option<(Answer, T)>;
    /// Asks for the selected row, whose values the engine then sets.
    pub fn ask_row(&mut self, row: RowQuery, columns: Vec<String>, send: …);
    /// Asks what `str()` says of records not asked about (today
    /// `Computed::undescribed` + `State::describe_records`). A record whose
    /// request cannot be sent is listed without text, as today.
    pub fn describe_records(&mut self, send: impl FnMut(Request) -> bool);

    /// Takes in what the worker said (`now` for progress estimates).
    pub fn event(&mut self, event: Event, now: f64) -> Handled<T>;

    /// Every query fails with `error` (worker gone or replaced).
    pub fn drop_queries(&mut self, error: &str) -> Vec<(Answer, T)>;
    /// The runs that ended, with their durations; `started` is left empty for
    /// the caller to fill in.
    pub fn ended(&mut self, now: f64) -> Vec<RunRecord>;
    /// The runs underway, as `Snapshot::running` has them; `started` left
    /// empty, `cancellable` as the engine says (the follower overrides it).
    pub fn running(&self, now: f64) -> Vec<Run>;
    /// A run the caller will not send after all (the follower's stale queue).
    pub fn abandon(&mut self, run: RunId);
    /// The records of the nodes with the texts known so far
    /// (`Computed::annotation_views`).
    pub fn annotation_views(&self) -> BTreeMap<NodeId, NodeAnnotations>;
}
```

`Driver::event` handles:

- `Done`, `Failed`, `Cancelled` and `Debug`: to the engine. The run's entry in
  `started` stays until `ended` takes it, as both copies do today.
- `Progress`: `engine.progress(run, n, total, now - started)`. Nothing if the
  run has no start.
- `Page`, `Image`, `Frame`, `Value`, `Plugin` and `Export`: matched to the
  pending query by `id` and returned as `Answer`.
  - `Frame`: always take `set` out of the frame and call
    `engine.set_by_plot(query.run, set)`, as the session does today. After
    step 0 a browser worker never sends a non-empty `set`, and `set_by_plot`
    returns at once for an empty one. So this is also right for the follower.
    It must not apply values there: the parameters belong to the server.
  - `Plugin`: answers `Pending::Reply(Query::Plugin)` with `PluginData`, and
    `Pending::PluginFile` with the payload.
- `Row`: `engine.select_row(query.table, query.run, row)` when the row is
  `Ok`; otherwise nothing.
- `Described`: fills `texts` as `session.rs:1818` does.
- `Loaded`, `LoadError` and `Log`: returned as `Unhandled`.

`Changed` versus no change must match today's code exactly. The session
returns early, without `publish`, for `Log`, `Export`, `Page`, `Image`, `Value`
and `Plugin`, and for `Frame` without setters. It publishes for everything
else. Encode that in the variants, and test it.

Query ids are per driver (per worker): every request goes to one worker, and
its answers come back from that same worker. That replaces
`State::queries: HashMap<u64, (worker_id, Query)>` and its filtering in
`drop_queries`.

## Steps

### Step 0: refuse browser nodes that a plugin shows

- In `check_browser` (`crates/plexure-core/src/graph/builder.rs:498`), for a
  browser node:
  - refuse `node.view == Some(ViewKind::Plugin(_))`, with a new
    `GraphError::BrowserPlugin { node, plugin }` (`graph.rs:569`). Suggested
    message: "node `{node}` cannot be a browser node: it is shown by the plugin
    `{plugin}`, and browsers run no plugins".
  - extend the refusal of `EdgeKind::Setter | EdgeKind::Select` with
    `EdgeKind::Feedback`. A node with feedback edges is shown by a plugin, so
    the first check already catches it, but this keeps the rule complete if
    the two ever come apart.
- Check how `ViewKind::Plugin` is set when the plugin's cargo feature is off
  (the return is then an unsupported output). A build without the plugin must
  neither crash nor refuse differently from a build with it. Say in the commit
  message what you found.
- Tests:
  - Rust, in `graph.rs`'s `mod tests` (line 986) or next to the builder: a
    browser node with `view: Some(ViewKind::Plugin(..))` is refused; the same
    node without `browser` is accepted.
  - Python, in `tests/lib/test_graph.py`: next to the existing refusals of
    `select` (l. 938) and `setter` (l. 1015) on browser nodes, add one for a
    browser node returning `plexure.ext.imgui.ImGui` (skip when `imgui_bundle`
    is missing, as the imgui tests do), and one for `@plexure.view(NAME)` on a
    browser node.
- `docs/specification.md`, "Restrictions" (around line 2527): beside "`select`
  or `setter` on a browser node", add "a browser node shown by a plugin
  (browsers run no plugins)". Check the spec's section on browser nodes, and
  `python/plexure/guide.md` if it lists what browser nodes cannot do.
- `docs/plugins.md`, "Open points": the first bullet becomes "Browsers
  (Pyodide) run no plugin: a browser node shown by one fails the import".
- Commit: `fix: a browser node shown by a plugin fails the import`.

### Step 1: the driver, with tests

- Add `driver.rs` as designed, using plan 1's `Query` and `Reply`. Export it from
  `lib.rs`.
- Move into it the code that already exists:
  - the bodies of `Computed::ended`, `Computed::send` (without the channel),
    `Computed::annotation_views`, `Computed::undescribed` and
    `State::describe_records`;
  - the answer arms of `Inner::event`;
  - `browser.rs`'s `fn ended`;
  - the progress arm.
- Unit tests in `driver.rs`, with a small graph like `browser.rs`'s test
  `graph()` and an `Engine::new(Place::All)`:
  - a `Run` request notes its start, and `Done` makes an `ended` record with the
    right duration;
  - `Progress` uses the time since the start;
  - each answer kind is matched by id; an unknown id is `Nothing`;
  - `drop_queries` fails every pending query with the error shapes of
    `Query::fail` (plan 1);
  - `ask` whose `send` returns false gives the failure back at once;
  - `Row` sets the parameters through the engine; `Described` fills the texts,
    and `annotation_views` shows them;
  - `Frame` with `set` changes the engine's parameters through
    `set_by_plot`, and the frame answered no longer carries `set`;
  - `Changed` versus `Answer { changed: false }` as listed above.
- Nothing uses the driver yet.
- Commit: `refactor: Driver connects an engine to a worker`.

### Step 2: the session uses it

In `crates/plexure-cli/src/session.rs`:

- `Computed { engine, started, texts, described, … }` becomes
  `Computed { driver: Driver<Token>, … }`, where
  `type Token = Box<dyn FnOnce(Answer) + Send>`. Each caller's typed callback
  is wrapped into one that unpacks its `Answer` variant.
- Replace `computed.engine` with `computed.driver.engine()` / `engine_mut()`
  throughout (about 60 places), or add a `Computed::engine()` accessor.
- Add a clock: `State::epoch: Instant`, and `fn now(&self) -> f64` (seconds
  since `epoch`). Pass it to `take_requests`, `event`, `ended` and `running`.
  Wall-clock times (`Run::started`, `RunRecord::started`) are worked out from
  `now − duration`, with a helper like the web's `time_of_day(ago)`
  (`plexure-web/src/lib.rs:98`) written with `jiff`, as `Computed::send` does
  today. The `HH:MM:SS` shown must not change.
- `Computed::send` becomes `driver.take_requests(now)` followed by sending each
  request on the worker's channel.
- `Session::ask` (l. 1409), `plugin_all` (l. 1251), `export` (l. 1347) and
  `select` (l. 1097) go through `driver.ask*` on `state.shown` (or on each
  session's driver, for `plugin_all`). A failure returned by `ask` is
  delivered at once, outside the lock if possible, as today.
- Delete `State::queries`, `next_query`, `answered` and `enum Query`.
  `State::drop_queries(worker)` becomes `computed.driver.drop_queries(GONE)`,
  with the answers delivered, in the same places: `park`, `shutdown`, the
  reload branch of `loaded` and the worker's exit.
- `Inner::event`: keep the routing to `loading` / `shown` / `parked` /
  `retiring` and the `Loaded`, `LoadError`, `Log` and exit arms. Everything else
  becomes `computed.driver.event(event, now)`, followed by acting on `Handled`:
  - deliver an answer;
  - `publish` unless nothing changed;
  - for `Unhandled`, fall through to the arms that stay.
- `retired` (l. 1719) feeds `Done`, `Failed` and `Cancelled` to
  `driver.event` and ignores the result.
- `Session::snapshot` takes `running` from `driver.running(now)` and fills in
  `started`, and `annotations` from `driver.annotation_views()`.
- `Inner::publish` calls `driver.describe_records(...)` for the shown file and
  `driver.ended(now)` for each `Computed`.
- Tests: `cargo test --workspace`. The session tests in
  `crates/plexure-cli/tests/cli.rs` and `commands.rs` run real workers and are
  the regression test here: all must pass unchanged.
- Commit: `refactor: the session computes through a Driver`.

### Step 3: the follower uses it

In `crates/plexure-core/src/browser.rs`:

- `Following { engine, started, … }` becomes `Following { driver: Driver<()>, … }`.
- Delete `enum Query`, `Follower::queries`, `next_query`, `ask`, `fail` and
  `drop_queries`. Queries now live per `Following`. Make sure that `switch`
  still fails the outgoing following's queries *even when it is parked*, as
  `self.drop_queries()` at the top of `switch` does today. The same goes for
  `lose`.
- Replace `pages`, `images`, `frames` and `values` (and their `take_*`) with
  `replies: Vec<Reply>` and `take_replies()`. In `plexure-web`,
  `ServerBackend::poll_replies` extends with `take_replies()`. The UI already
  takes them in the right order (see plan 1).
- `receive`:
  - keep the generation lookup and the `Log` arm;
  - keep the `Loaded` / `LoadError` arms (shape check, `imported_sources`,
    `Action::Prepare`);
  - before passing `Done`, `Failed` or `Cancelled` on, clear `busy` for that
    run;
  - hand everything else to `following.driver.event(event, now)`; answers go
    to `self.replies`, and `Changed` sets `self.changed` for the current
    following.
- `pump`:
  - `following.engine.take_requests()` plus the start bookkeeping becomes
    `following.driver.take_requests(now)`;
  - a stale run dropped from the queue calls `driver.abandon(run)` instead of
    `engine.abandon` plus `started.remove`;
  - keep the rest (queue, busy, imports, fetching, `Forget` of imported
    results).
- `fn ended` becomes `driver.ended(now)`.
- `snapshot` takes the browser's runs from `driver.running(now)` and then sets
  `cancellable` and `cancelling` to `false` on each. Pyodide cannot stop a
  run, and the engine's `is_cancellable` would say true for nodes with a `Run`
  or `ShouldStop` input.
- Tests: the follower's tests (`browser.rs`, `mod tests`) must pass with only
  accessor changes (`take_pages` → `take_replies`, etc.).
- Commit: `refactor: the browser follower computes through a Driver`.

### Step 4: documentation

- `docs/architecture.typ`:
  - §3, the paragraph on state machines: add `Driver` (`driver.rs`), which
    connects an engine to one worker, used by both the session and the
    follower.
  - §5 The session: the reader thread hands events to `computed.driver`;
    queries live in the driver.
  - §7 Browser nodes: the follower holds a `Driver` per worker.
  - Update the condensed code block in §5 to show `driver.event(...)`.
- `AGENTS.md`, bullet "Computing:": mention `plexure-core/src/driver.rs`
  between the engine and the session and follower. Where the "Runs" tab bullet
  says durations are added by `session.rs` and `browser.rs`, it is now the
  driver.
- `just pdf` to check the Typst.
- Delete this plan (`docs/refactoring/02-engine-driver.md`). If it is the last
  one left, delete `docs/refactoring/README.md` and the folder too.
- Commit: `docs: the engine driver`.

## Done when

- A browser node shown by a plugin fails the import, tested in Rust and pytest,
  and the specification says so.
- `grep -n "enum Query" crates/plexure-cli/src/session.rs crates/plexure-core/src/browser.rs`
  finds nothing.
- `Computed` and `Following` have no `started`, `queries`, `texts` or
  `described` fields of their own.
- `driver.rs` has unit tests for each item listed in step 1.
- All checks pass. CI's `e2e` covers browser nodes, and `cargo-test` covers
  the session against a real worker.

## Pitfalls

- **The lock.** The session's callbacks must not call back into the session
  (`Session::page` says so). When `drop_queries` or a failed `ask` produces
  answers while the lock is held, deliver them the way the code does today:
  `State::drop_queries` already calls them under the lock, so that is fine,
  but do not add new calls into the session from a callback.
- **Retiring and parked computeds** each have their own driver. Plugin
  queries over all files (`plugin_all`) register one pending entry per file's
  driver. The token is that file's part of the gathered reply.
- **Reloading keeps the engine** (`loaded`, reload branch, l. 1661): keep the
  driver too, and only `drop_queries` it, as the old worker's queries die
  with it. Do not reset `started`, `texts` or `described`; they are not reset
  today either.
- **Time.** The follower's `now` is egui's `i.time` (seconds); the session's
  is seconds since `epoch`. The driver only takes differences, so the two
  clocks never meet.
- **The `set` of frames** is handled the same way for both only because step 0
  guarantees that browser frames have none. Do step 0 first, and do not
  weaken `check_browser` later without making the follower send what was set
  to the server, as an action, instead of applying it locally.
