# Plan 1: one vocabulary of actions and queries between UI and frontend

Read `README.md` in this folder first for the conventions of every step.

## Goal

Today every thing the UI can do or ask for is written out four or five
times:

- a method (or a request/poll pair) of `trait Backend` (`crates/plexure-ui/src/lib.rs:114`,
  about 50 methods);
- an implementation in `LocalBackend` (`crates/plexure-cli/src/ui.rs`, native);
- an implementation in `ServerBackend` (`crates/plexure-web/src/lib.rs:897`, wasm;
  builds JSON bodies, picks a route, decodes the answer);
- an implementation in the test `Mock` (`crates/plexure-ui/src/testing.rs:269`);
- an axum route (`crates/plexure-cli/src/web.rs:523–742`, 40 routes, 34 of
  them POST routes for the UI) and a `Session`
  method (`crates/plexure-cli/src/session.rs`).

Stamping actions with `graph_version` is also copied into every native and web
method that needs it.

After this plan:

- `plexure-core` has three enums: `Action` (what the user does), `Query` (what
  the UI asks for) and `Reply` (the answer to a query).
- `Backend` shrinks to about 8 methods.
- The web server has one `POST /action` and one `POST /query` in place of 34 POST
  routes.
- The session has one `Session::apply` and one `Session::query` that dispatch.

Adding an action then means one enum variant plus one match arm in
`Session::apply`. The compiler points to the backends and the `Mock`, where the
new variant needs an arm too.

## Scope

In scope: the UI ↔ frontend boundary (`Backend`, its three implementations,
the web routes the UI uses, and the session's entry points for them).

Out of scope, unchanged:

- the worker protocol (`protocol.rs`);
- the control socket (`command.rs`, `control.rs`, `client.rs`): it keeps
  calling the typed `Session` methods (`assign`, `act`, `want`, `page`, `image`,
  `value`, `plugin`, …);
- `GET /state.json`, `GET /events` (server-sent events, with the `log` and
  `runs` streams), `GET /browser`, `POST /data` and `GET /pyodide/{file}`. The
  last three are the browser follower's own channel, not the UI's;
- `Backend::poll_logs` / `poll_runs`: they are streams, not queries, and stay as
  they are.

No behaviour changes. In particular, keep:

- that actions are only accepted with `content-type: application/json` (the
  cross-site protection that `parameters_are_only_accepted_as_json` in
  `crates/plexure-cli/tests/cli.rs` tests);
- the root access rules (`refusal` in `web.rs`) for changing the root, listing
  folders and browsing paths;
- the gzip of frames and the binary formats of images, frames and plugin
  replies;
- the special handling of browser runs in `ServerBackend` (the follower answers
  them; see step 5);
- the repaint rules for stats replies (see step 4 and step 5).

## Target design

### `crates/plexure-core/src/frontend.rs` (new)

Re-export the module's types from `lib.rs`. The names below are proposals;
follow the code base's naming where it reads better.

```rust
/// What the user did, for the session shown. Answered by a new snapshot.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum Action {
    Reload,
    /// Sent by a backend's watcher, not by the UI.
    ReloadIfChanged,
    /// Likewise.
    CheckChanges,
    Restore(Restore),
    SetParameter { key: ParamKey, text: Option<String> },
    ForgetRecent { key: ParamKey, value: String },
    ResetParameters,
    SelectRow(RowQuery),          // graph-checked
    Unselect(TableRef),           // graph-checked
    Annotate(Edit),               // graph-checked
    Recompute(NodeId),            // graph-checked
    ClearResults(NodeId),         // graph-checked
    Resume(NodeId),               // graph-checked
    Cancel(RunId),
    Confirm(RunId),
    /// Its own graph version: that of what the UI has in view.
    Demand { graph_version: u64, nodes: BTreeSet<String>, debug: BTreeSet<String> },
    SetTheme(bool),
    SetPyodide(PyodideMode),
    OpenFile(String),
    ChangeRoot(String),           // access-checked by the web server
    Shutdown(String),
    ClearLogs,
    ClearRuns,
}

impl Action {
    /// Whether the session ignores it unless it is for the graph shown
    /// (today: select, unselect, annotate, recompute, clear, resume).
    pub fn is_for_graph(&self) -> bool;
    /// Whether the web server answers it with a snapshot; else 204 No Content
    /// (today: check, changes, logs/clear, runs/clear).
    pub fn answers_with_snapshot(&self) -> bool;
}

/// An action as a frontend sends it to the session.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ActionRequest {
    /// Of the latest snapshot the backend handed to the app.
    pub graph_version: u64,
    /// Which UI it is (`Demand::client` today); 0 for the native app.
    pub client: u64,
    pub action: Action,
}

/// What the UI asks for. Every query is answered exactly once.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "query", rename_all = "snake_case")]
pub enum Query {
    Page(PageQuery),
    Image(ImageQuery),        // binary reply
    Frame(InteractQuery),     // binary reply, gzipped when accepted
    Value(ValueQuery),
    Plugin(PluginQuery),      // binary reply
    PluginAll(PluginAllQuery),
    Stats,
    Dir(DirQuery),
    Search(SearchQuery),      // slow
    Doc(DocQuery),            // slow
    Folders(FolderQuery),     // access-checked
    Paths(PathQuery),         // slow, confined by access
}

#[derive(Clone, Debug, PartialEq)]
pub enum Reply {
    Page(Page),
    Image(ImageData),
    Frame(FrameData),
    Value(ValueData),
    Plugin(PluginData),
    PluginAll(PluginAllData),
    Stats(Stats),
    Dir(Listing),
    Search(Search),
    Doc(FileDoc),
    Folders(Folders),
    Paths(PathListing),
}

impl Query {
    /// The reply saying that it failed, and why. Moves the constructors that
    /// today sit in `Session`'s `Query::fail`
    /// (`session.rs:299`) and in the closures `ServerBackend` passes to
    /// `query(...)` (`plexure-web/src/lib.rs`).
    pub fn fail(self, error: String) -> Reply;
    /// Whether answering may take long (reads many files): run it off the
    /// thread asking. Today: Search, Doc, Paths.
    pub fn slow(&self) -> bool;
    /// Whether the answer travels as bytes (header length, header, data) rather
    /// than JSON: Image, Frame, Plugin.
    pub fn binary(&self) -> bool;
    /// The run it is about, for the browser's own runs (`is_browser_run`):
    /// Page, Image, Frame, Value.
    pub fn run(&self) -> Option<RunId>;
    /// Decodes the server's answer: JSON for most, the parts of
    /// `ImageData::from_parts`, `FrameData::from_parts`, or a plugin's
    /// header and data, for binary ones.
    pub fn decode_json(self, text: &str) -> Result<Reply, String>;
    pub fn decode_parts(self, header: &[u8], data: Vec<u8>) -> Result<Reply, String>;
}

impl Reply {
    /// The body of `POST /query`: `(binary, bytes)`, with the existing
    /// `ImageData::into_bytes`, `FrameData::into_bytes`,
    /// `PluginReply::into_bytes`, else JSON of the inner value.
    pub fn into_body(self) -> (bool, Vec<u8>);
}
```

Move the plugin-header parsing that is now in `fetch_plugin`
(`plexure-web/src/lib.rs:250`) into `PluginReply::from_parts` in core, next to
`into_bytes`.

Unit-test in core:

- a round trip of every `Query` and `Reply` through `decode_*` and `into_body`;
- the serde tags (`{"action":"set_parameter",…}`, `{"query":"page",…}`);
- `fail` producing the same error shapes as today.

### `trait Backend` (`plexure-ui/src/lib.rs`)

```rust
pub trait Backend {
    fn offline(&self) -> bool { false }
    fn computes_in_browser(&self) -> bool { false }
    /// As today: what a changed file is to do, on a timer of the backend.
    fn watch(&mut self, ctx: &Context, on_change: OnChange);
    /// Does something; the outcome arrives as a snapshot.
    fn send(&mut self, ctx: &Context, action: Action);
    /// Asks something; answered exactly once through `poll_replies`.
    fn ask(&mut self, ctx: &Context, query: Query);
    fn poll(&mut self, ctx: &Context) -> Option<Snapshot>;
    /// The replies that arrived since the last call. Like `poll`, an
    /// implementation has to get a repaint requested (but see stats).
    fn poll_replies(&mut self, ctx: &Context) -> Vec<Reply>;
    fn poll_logs(&mut self, _ctx: &Context) -> Vec<LogUpdate> { Vec::new() }
    fn poll_runs(&mut self, _ctx: &Context) -> Vec<RunUpdate> { Vec::new() }
}
```

Move the doc comments of today's methods onto the matching `Action` / `Query`
variants. They say what each one means, and must not be lost.

### Web server

- `POST /action`, body `ActionRequest` (JSON only):
  - `ChangeRoot` refused by `refusal(...)`: 403 with the reason, as `/root`
    does now.
  - Otherwise `session.apply(request)`, then the snapshot (as `state(&s)`
    does) if `answers_with_snapshot()`, else 204.
- `POST /query`, body `Query` (JSON):
  - `Folders` when refused: the `Folders { entries: Err(why), … }` reply that
    `folders` builds today.
  - `Paths`: `confined = refusal(...).is_some()`, as `browse` does today.
  - `slow()` queries run in `spawn_blocking`.
  - Others: `session.query(...)` with a oneshot channel.
  - Response: `application/octet-stream` for binary replies, gzipped for
    `Frame` when `accepts_gzip`, as `interact` does today; else
    `application/json`.
- Remove the 34 POST routes replaced by those two. Keep `GET /state.json`,
  `GET /events`, `GET /stats`, `GET /browser`, `POST /data`,
  `GET /pyodide/{file}` and the asset fallback.
- `Query::Stats` on the web keeps using `GET /stats`, not `/query`.
  `test_the_server_is_not_polled` (`tests/e2e/test_web.py:696`) checks that an
  idle page requests nothing but `/stats`. Routing stats through `/query`
  would make that check accept any query.
- Rewrite the doc comment of `router` (`web.rs:492–518`) to list the routes
  that remain.

### Session

Add two dispatchers. Keep the typed methods they call; the control socket and
the tests use them.

```rust
impl Session {
    /// What a frontend's UI did.
    pub fn apply(&self, request: ActionRequest);
    /// What a frontend's UI asks; `reply` is called once, perhaps on another
    /// thread, perhaps before this returns. `confined`: paths only below the
    /// root (see `Self::browse`).
    pub fn query(&self, query: Query, confined: bool, reply: impl FnOnce(Reply) + Send + 'static);
}
```

`apply` maps each variant to the existing method. For graph-checked variants it
builds the existing `NodeAction` / `SelectRow` / `Unselect` / `AnnotateRequest`
from `request.graph_version`. `Demand` builds `Demand` with `request.client`.
`ChangeRoot` calls `set_root` and prints the error as both frontends do now.
Access is checked by the web server before this call. The native app may always
change the root.

## Steps

Each step compiles and passes the tests on its own. Commit and push after each
one.

### Step 1: the vocabulary in core

- Add `frontend.rs` with `Action`, `ActionRequest`, `Query`, `Reply` and their
  helper methods, `PluginReply::from_parts`, and the unit tests above.
- Nothing uses it yet.
- Commit: `refactor: Action, Query and Reply between the UI and its frontend`.

### Step 2: the session's dispatchers

- Add `Session::apply` and `Session::query` as above.
- `query` routes:
  - `Page`, `Image`, `Frame`, `Value`, `Plugin` and `PluginAll` to the existing
    async methods, wrapping their answers in `Reply`;
  - `Stats`, `Dir`, `Doc`, `Search`, `Folders` and `Paths` to the synchronous
    ones, calling `reply` inline.
- Add tests in `crates/plexure-cli/tests/cli.rs`:
  - `apply` with a stale `graph_version` changes nothing for `Recompute`;
  - `query(Query::Page …)` answers like `page` does.
- Commit: `refactor: Session::apply and Session::query`.

### Step 3: the web routes

- Add `POST /action` and `POST /query` to `web.rs` as designed. Keep the old
  routes for now.
- Port the tests in `crates/plexure-cli/tests/cli.rs` that post to old routes
  (`/check`, `/reload`, `/parameter`, `/open`, `/image`, `/value`; see
  `send(&router, post(...))` and `post_json(...)`) to the new ones.
  `parameters_are_only_accepted_as_json` must still get 415 for `text/plain`
  on `/action`.
- Add tests:
  - `ChangeRoot` refused gives 403;
  - `Folders` refused gives the error reply;
  - `Frame` with `accept-encoding: gzip` comes gzipped.
- Commit: `refactor: POST /action and /query`.

### Step 4: `Backend` becomes send/ask, with all three implementations

These go together: the trait, the UI's call sites, `LocalBackend`,
`ServerBackend` and `Mock`.

**Trait and UI**
- Replace the trait as designed.
- Replace each call site with `backend.send(ctx, Action::…)` or
  `backend.ask(ctx, Query::…)`. Find them with
  `grep -rn "backend\." crates/plexure-ui/src crates/plexure-gstreamer crates/plexure-imgui`.
  - Queries: `table_view.rs:361`, `image_view.rs:725, 820, 1153`,
    `folder_dialog.rs:70`, `path_dialog.rs:126`, `plugin.rs:158, 166`
    (`Host`), `file_view.rs:271, 280, 287`, `lib.rs:926, 1254`.
  - Actions: the rest. Most are in `lib.rs`; `live_view.rs`, `runs_view.rs` and
    the dialogs have some.
- In `PlexureApp` (`lib.rs:903–951`), replace the twelve `poll_*` loops with
  one `for reply in backend.poll_replies(ctx)` and a `match` that hands each
  reply where the loop handed it before. Collect `Page`, `Image` and `Frame`
  into the three `Vec`s that the code after `backend.poll(ctx)` uses today. Keep
  the order: replies first, then `poll`, then logs and runs.

**`LocalBackend` (`plexure-cli/src/ui.rs`)**
- Replace the ten channels and `Vec`s with one
  `(Sender<Reply>, Receiver<Reply>)`.
- `send` calls `session.apply(ActionRequest { graph_version: self.graph_version, client: 0, action })`.
- `ask`: a `slow()` query runs on a thread of its own, as `search_files` does
  today. Others go straight to `session.query(q, false, …)`.
- Every reply requests a repaint, **except `Stats`**: today `request_stats`
  stores the answer without a repaint, and the status asks once a second.
  Repainting for it would cost a frame each second.
- The watcher sends `ReloadIfChanged` / `CheckChanges` through
  `session.apply`, or keeps calling the session directly. Both are fine.

**`ServerBackend` (`plexure-web/src/lib.rs`)**
- Replace `pages`, `images`, `frames`, `values`, `plugin`, `plugin_all`,
  `listings`, `file_docs`, `searches`, `folders`, `paths` and `stats` with one
  `replies: Rc<RefCell<Vec<Reply>>>`. Keep `stats_answered`.
- `send`: first what the browser does itself (today's methods are the
  reference), then post `ActionRequest` to `/action` through `request(...)`.
  An empty answer (204) is not a snapshot: only parse the body if there is
  one. Today's special cases:

  | Action | Today |
  | --- | --- |
  | `Confirm(run)` with `is_browser_run(run)` | `follower.confirm`, not posted |
  | `Resume(node)` | `follower.resume`, **and** posted |
  | `Demand` | `follower.set_demand` / `set_debug`; stored in `self.demand` (re-posted on reconnect by `post_demand`), then posted |
  | `Recompute(node)` | if `follower.recompute(node)` is true, not posted |
  | `ClearLogs` / `ClearRuns` | `follower.clear_logs` / `clear_runs`, then posted (warning logged on error, no snapshot) |
  | `ReloadIfChanged` / `CheckChanges` | posted by the watcher's `check(...)` |

- `ask`:
  - `Page`, `Image`, `Frame` and `Value` whose `run()` is a browser run go to
    the follower, as today, including the immediate `browser.update` for
    `Frame`.
  - `Stats` keeps today's code, which merges the browser's memory into the
    server's answer and requests a repaint only for the first answer.
  - Every other query goes through one generic helper (it replaces `query`,
    `fetch_image`, `fetch_frame` and `fetch_plugin`): it posts to `/query`,
    decodes with `decode_parts` (via `fetch_binary`) or `decode_json`, and on
    an error pushes `q.fail(error)`. When the server is `gone`, it pushes
    nothing, as today.
- `poll_replies`: drain `replies`, then append the follower's
  `take_pages` / `take_images` / `take_frames` / `take_values`, wrapped in
  `Reply`.

**`Mock` (`plexure-ui/src/testing.rs`)**
- Implement `send` and `ask` with a `match` that runs the body of today's
  method for each variant. Keep every `MockState` field and every
  `calls.push(...)` string exactly as they are: `crates/plexure-ui/src/tests.rs`
  (about 5,000 lines) and `crates/plexure-gstreamer/src/ui/tests.rs` assert on
  them.
- `poll_replies` drains the answer `Vec`s into `Reply`s.
- Keep `plugin_handler` / `plugin_all_handler`: the gstreamer tests use them.

- Commit: `refactor: Backend is send/ask/poll_replies`.

### Step 5: remove the old routes, port the remaining tests

- Delete the old POST routes and their handlers from `web.rs`: `table`, `image`,
  `interact`, `plugin`, `plugin_all`, `files`, `browse`, `doc`, `search`,
  `folders`, `root`, `value`, and the closures in `routes`.
- Port what still posts to them:
  - `tests/e2e/test_web.py:264`: posts `/parameter`. Becomes
    `/action` with `{"graph_version": …, "client": 0, "action": {"action": "set_parameter", "key": …, "text": "5"}}`.
    `graph_version` is not checked for `SetParameter`; take it from
    `/state.json` anyway.
  - `tests/e2e/test_web.py:718`: posts `/reload`.
  - `nix/checks/examples.nix:26`: posts `/restore`. Becomes `/action` with
    `"action": {"action": "restore", …}`.
  - `crates/plexure-cli/tests/cli.rs`: anything not ported in step 3.
  - Grep the whole repo for `"/parameter"`, `"/reload"` and the other old
    paths, including `examples/`, `scripts/` and `docs/`.
- Remove the body structs of `plexure-core/src/state.rs` that nothing uses any
  more: `SetParameter`, `ForgetRecent`, `SetTheme`, `RunAction`, `OpenFile`,
  `ChangeRoot`, `SetPyodide` and `Shutdown`. Check each with grep first.
  `NodeAction`, `SelectRow`, `Unselect`, `AnnotateRequest` and `Demand` are
  still arguments of `Session` methods: keep those.
- Commit: `refactor: drop the old POST routes`.

### Step 6: documentation

- `AGENTS.md`, bullet "The shared UI (`plexure-ui`) shows `Snapshot`s…":
  replace the long route list with `POST /action` (`ActionRequest`) and
  `POST /query` (`Query`; binary replies for images, frames and plugins), plus
  the routes that remain.
- `AGENTS.md`: replace mentions of `Backend::demand`, `Backend::select_row`,
  `Backend::watch`, `Backend::poll_logs`, `poll_runs` and
  `request_plugin`/`poll_plugin` with `Action::Demand`, `Action::SelectRow`,
  `Query::Plugin`, …. Find them with `grep -n "Backend::" AGENTS.md`.
- `docs/architecture.typ` §6 Frontends: the trait is `send`/`ask`/`poll`/
  `poll_replies`; the web server's actions and queries are two routes. §9
  Plugins: `Backend::request_plugin`/`poll_plugin` and `POST /plugin` become
  `Query::Plugin` and `POST /query`. "Where to look", row "a new HTTP action":
  a variant of `Action` (or `Query`) and its arm in `Session::apply` (or
  `query`).
- `docs/specification.md` and `docs/plugins.md` mention `POST /plugin` and
  `/plugin-all`: say `POST /query` with `Query::Plugin` / `PluginAll`.
- Build the PDF (`just pdf`) to check that the Typst compiles.
- Delete this plan (`docs/refactoring/01-actions-and-queries.md`). If it is the
  last one left, delete `docs/refactoring/README.md` and the folder too.
- Commit: `docs: actions and queries`.

## Done when

- `trait Backend` has the methods of the design and no others.
- `web.rs` has only `/action` and `/query` among the POST routes the UI uses.
- `grep -rn "fn request_page\|fn poll_pages\|\"/table\"\|\"/parameter\"" crates tests nix`
  finds nothing.
- All checks pass (CI runs the Playwright `e2e` and `examples`).

## Pitfalls

- `PlexureApp` reads replies **before** `backend.poll`, and in the web backend
  `poll` is where the follower runs (`browser.update`). Keep that order, or the
  follower's answers arrive a frame later.
- `Demand` carries its own `graph_version`, the one the UI passes today. Do not
  replace it with the envelope's: they can differ for a frame after a reload.
- `Cancel` and `Confirm` are not graph-checked today, since run ids are unique.
  Do not add a check.
- `SetParameter` is not graph-checked today either; keep it that way. Changing
  it is a behaviour change: ask the user first.
- `Query::fail` for `Doc` gives `FileDoc { doc: None }` (no error), and for
  `Stats` the web backend uses `Stats::default()` for the server's part. Keep
  those shapes.
- The wasm crate only compiles real code on `wasm32`. Run the wasm clippy
  command from the README, or step 4 can look green while `plexure-web` is
  broken.
