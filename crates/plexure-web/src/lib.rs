//! WebAssembly entry point: runs the plexure UI inside a `<canvas>`.

#[cfg(target_arch = "wasm32")]
mod web {
    use eframe::egui::Context;
    use js_sys::{Array, Uint8Array};
    use plexure_core::{
        Action, AnnotateRequest, BrowserMemory, Bundle, COMMIT, COMMIT_EVENT, COMMIT_HEADER,
        ChangeRoot, Connection, DataReply, Demand, DirQuery, DocQuery, Edit, Event, ExportQuery,
        FileDoc, FolderQuery, Folders, Follower, ForgetRecent, FrameData, ImageData, ImageQuery,
        InteractQuery, LOG_EVENT, Listing, LogBatch, NodeAction, NodeId, OpenFile, Page,
        PageAction, PageQuery, ParamKey, PathListing, PathQuery, PluginAllData, PluginAllQuery,
        PluginData, PluginQuery, PluginReply, PyodideMode, RUNS_EVENT, Restore, RowQuery,
        RunAction, RunBatch, SCHEMA_VERSION, Search, SearchQuery, SelectRow, SetParameter,
        SetPyodide, SetTheme, Shutdown, Snapshot, Stats, TableRef, Unselect, ValueData, ValueQuery,
        is_browser_run, page_action, wants_mirror,
    };
    use plexure_ui::{
        Backend, LogUpdate, OnChange, PlexureApp, RunUpdate, Store, WATCH_INTERVAL, window_title,
    };
    use std::cell::{Cell, RefCell};
    use std::collections::{BTreeMap, BTreeSet};
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        ErrorEvent, EventSource, Headers, HtmlCanvasElement, MessageEvent, RequestInit, Response,
        Worker, WorkerOptions, WorkerType,
    };

    /// The browser's database, see `db.js`.
    #[wasm_bindgen(module = "/src/db.js")]
    extern "C" {
        /// Opens it, discarding another version, and returns all entries as a JSON
        /// object.
        #[wasm_bindgen(catch)]
        async fn load(version: u32) -> Result<JsValue, JsValue>;
        #[wasm_bindgen(catch)]
        fn save(keys: Vec<String>, values: Vec<String>) -> Result<(), JsValue>;
    }

    /// How much memory the page uses, see `memory.js`.
    #[wasm_bindgen(module = "/src/memory.js")]
    extern "C" {
        #[wasm_bindgen(js_name = pageMemory)]
        fn page_memory() -> Option<f64>;
    }

    /// What the browser says the page uses, or at least the WebAssembly memory.
    fn browser_memory() -> BrowserMemory {
        match page_memory() {
            Some(bytes) => BrowserMemory {
                bytes: bytes as u64,
                wasm_only: false,
            },
            None => BrowserMemory {
                // In pages of 64 KiB.
                bytes: core::arch::wasm32::memory_size(0) as u64 * 65536,
                wasm_only: true,
            },
        }
    }

    struct BrowserStore;

    impl Store for BrowserStore {
        fn write(&mut self, entries: &[(String, String)]) {
            let (keys, values) = entries.iter().cloned().unzip();
            if let Err(e) = save(keys, values) {
                web_sys::console::warn_2(&"cannot save the state:".into(), &e);
            }
        }
    }

    /// What the database holds; `None` (e.g. when the browser does not allow
    /// storage) if it cannot be used.
    async fn stored() -> Option<BTreeMap<String, String>> {
        match load(SCHEMA_VERSION).await {
            Ok(json) => serde_json::from_str(&json.as_string()?).ok(),
            Err(e) => {
                web_sys::console::warn_2(&"nothing will be kept:".into(), &e);
                None
            }
        }
    }

    /// Seconds before opening the stream of events again after losing it: the first
    /// time, and at most, as it doubles for every attempt in vain.
    const REOPEN_AFTER: f64 = 0.5;
    const REOPEN_AFTER_MOST: f64 = 4.0;

    /// Seconds since some moment in the past.
    fn seconds() -> f64 {
        js_sys::Date::now() / 1000.0
    }

    /// The time of day it was `ago` seconds, e.g. `13:05:09`.
    fn time_of_day(ago: f64) -> String {
        let then = js_sys::Date::now() - ago * 1000.0;
        let date = js_sys::Date::new(&JsValue::from_f64(then));
        let (h, m, s) = (date.get_hours(), date.get_minutes(), date.get_seconds());
        format!("{h:02}:{m:02}:{s:02}")
    }

    /// Session storage key of the server commit the page was last reloaded for.
    const RELOADED_FOR: &str = "plexure-reloaded-for";

    thread_local! {
        /// A request did not reach the server, which [`ServerBackend`] has not
        /// noted yet.
        static LOST: Cell<bool> = const { Cell::new(false) };
        /// The page is being reloaded.
        static RELOADING: Cell<bool> = const { Cell::new(false) };
        /// Set if the page does not match the server and reloading did not help.
        static MISMATCH: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Reloads the page if it was not built from the commit the server answering with
    /// `response` was. Returns whether it is being reloaded.
    fn check_commit(response: &Response) -> bool {
        // Answers without it (e.g. a proxy's while the server is down) say nothing.
        match response.headers().get(COMMIT_HEADER) {
            Ok(Some(server)) => compare_commit(&server),
            _ => RELOADING.get(),
        }
    }

    /// [`check_commit`] for a server built from the commit `server`.
    fn compare_commit(server: &str) -> bool {
        if RELOADING.get() {
            return true;
        }
        let window = web_sys::window();
        let storage = window.as_ref().and_then(|w| w.session_storage().ok()?);
        let reloaded_for = storage
            .as_ref()
            .and_then(|s| s.get_item(RELOADED_FOR).ok()?);
        let action = page_action(COMMIT, server, reloaded_for.as_deref());
        // Only reload if it can be remembered, or it might never stop.
        let reloading = action == PageAction::Reload
            && storage.is_some_and(|s| s.set_item(RELOADED_FOR, server).is_ok())
            && window.is_some_and(|w| w.location().reload().is_ok());
        RELOADING.set(reloading);
        let mismatch = (action != PageAction::Keep && !reloading).then(|| {
            format!(
                "this page (commit {COMMIT}) does not match the plexure server \
                 (commit {server}); reload the page"
            )
        });
        MISMATCH.set(mismatch);
        reloading
    }

    /// Whether the server cannot be reached: nothing is to be asked of it, and a
    /// failure to is not worth telling.
    fn gone(server: &Server) -> bool {
        LOST.get() || server.borrow().offline()
    }

    /// [`describe`] for a request which did not get an answer.
    fn lost(error: JsValue) -> String {
        LOST.set(true);
        describe(error)
    }

    fn describe(error: JsValue) -> String {
        format!("cannot reach the plexure server: {error:?}")
    }

    /// Requests `path`; the answer of the server, if it is a successful one.
    async fn fetch_response(
        path: &str,
        body: Option<String>,
        post: bool,
    ) -> Result<Response, String> {
        let init = RequestInit::new();
        init.set_method(if post { "POST" } else { "GET" });
        if let Some(body) = body {
            let headers = Headers::new().map_err(describe)?;
            headers
                .set("content-type", "application/json")
                .map_err(describe)?;
            init.set_headers(&headers);
            init.set_body(&JsValue::from_str(&body));
        }
        let window = web_sys::window().ok_or("no window")?;
        let response = JsFuture::from(window.fetch_with_str_and_init(path, &init))
            .await
            .map_err(lost)?
            .dyn_into::<Response>()
            .map_err(describe)?;
        if check_commit(&response) {
            return Err("the plexure server was replaced, reloading the page".into());
        }
        // What a proxy answers while the server is down.
        if matches!(response.status(), 502..=504) {
            LOST.set(true);
        }
        if !response.ok() {
            return Err(format!(
                "the plexure server answered `{path}` with {} {}",
                response.status(),
                response.status_text()
            ));
        }
        Ok(response)
    }

    /// Requests `path` and returns the text the server answers with.
    async fn fetch_text(path: &str, body: Option<String>, post: bool) -> Result<String, String> {
        let response = fetch_response(path, body, post).await?;
        let text = JsFuture::from(response.text().map_err(describe)?)
            .await
            .map_err(lost)?;
        Ok(text.as_string().unwrap_or_default())
    }

    /// Posts to `path`, which answers with the length of a header, the header and
    /// then values.
    async fn fetch_binary(path: &str, body: String) -> Result<(Vec<u8>, Vec<u8>), String> {
        let response = fetch_response(path, Some(body), true).await?;
        let buffer = JsFuture::from(response.array_buffer().map_err(describe)?)
            .await
            .map_err(lost)?;
        let bytes = Uint8Array::new(&buffer);
        let short = || format!("the answer of `{path}` is cut short");
        let mut length = [0; 4];
        if bytes.length() < 4 {
            return Err(short());
        }
        bytes.subarray(0, 4).copy_to(&mut length);
        let end = u32::from_le_bytes(length)
            .checked_add(4)
            .filter(|&end| end <= bytes.length())
            .ok_or_else(short)?;
        // The values are copied into WebAssembly memory only once.
        let header = bytes.subarray(4, end).to_vec();
        let values = bytes.subarray(end, bytes.length()).to_vec();
        Ok((header, values))
    }

    /// Asks for an image, see [`ImageData::into_bytes`].
    async fn fetch_image(query: &ImageQuery) -> Result<ImageData, String> {
        let body = serde_json::to_string(query).expect("serializable");
        let (header, values) = fetch_binary("/image", body).await?;
        ImageData::from_parts(&header, values)
    }

    /// Asks a plugin, see [`PluginReply::into_bytes`].
    async fn fetch_plugin(query: &PluginQuery) -> Result<PluginReply, String> {
        let body = serde_json::to_string(query).expect("serializable");
        let (header, data) = fetch_binary("/plugin", body).await?;
        let content = serde_json::from_slice(&header).map_err(|e| e.to_string())?;
        Ok(PluginReply { content, data })
    }

    /// Asks for a frame of an interactive plot, see [`FrameData::into_bytes`].
    async fn fetch_frame(query: &InteractQuery) -> Result<FrameData, String> {
        let body = serde_json::to_string(query).expect("serializable");
        let (header, values) = fetch_binary("/interact", body).await?;
        FrameData::from_parts(&header, values)
    }

    /// Requests `path` and parses the JSON the server answers with.
    async fn fetch_json<A: serde::de::DeserializeOwned>(
        path: &str,
        body: Option<String>,
        post: bool,
    ) -> Result<A, String> {
        let text = fetch_text(path, body, post).await?;
        serde_json::from_str(&text).map_err(|e| e.to_string())
    }

    /// Requests `path` and parses the [`Snapshot`] the server answers with.
    async fn fetch(path: &str, body: Option<String>, post: bool) -> Result<Snapshot, String> {
        Snapshot::from_json(&fetch_text(path, body, post).await?).map_err(|e| e.to_string())
    }

    /// What arrives for the [`Follower`] between frames.
    enum Arrival {
        /// From the worker of a generation; `Err` if it failed.
        Event(u64, Result<Event, String>),
        /// The server's answer to [`Action::Fetch`].
        Data(u64, u64, Result<DataReply, String>),
        /// The sources for the worker of a generation.
        Bundle(u64, Result<Bundle, String>),
        /// The server could not be reached for this.
        Unanswered(Wanted),
    }

    /// What the [`Browser`] asks the server.
    #[derive(Clone, Copy)]
    enum Wanted {
        /// The sources for the worker of a generation.
        Bundle(u64),
        /// The data of a run, for that worker.
        Data(u64, u64),
    }

    type Arrivals = Rc<RefCell<Vec<Arrival>>>;

    fn arrive(arrivals: &Arrivals, ctx: &Context, arrival: Arrival) {
        arrivals.borrow_mut().push(arrival);
        ctx.request_repaint();
    }

    /// A web worker computing browser nodes, see `pyodide_worker.js`. Dropping it
    /// ends it.
    struct PyWorker {
        /// Of what it says; 0 while it is a spare.
        generation: Rc<Cell<u64>>,
        /// It said something as a spare, which it only does when it fails.
        failed: Rc<Cell<bool>>,
        /// The size of its WebAssembly memory, as it last said.
        memory: Rc<Cell<Option<u64>>>,
        worker: Worker,
        // Kept alive as long as the worker.
        _on_message: Closure<dyn FnMut(MessageEvent)>,
        _on_error: Closure<dyn FnMut(ErrorEvent)>,
    }

    impl Drop for PyWorker {
        fn drop(&mut self) {
            self.worker.set_onmessage(None);
            self.worker.set_onerror(None);
            self.worker.terminate();
        }
    }

    impl PyWorker {
        /// A spare; [`Self::generation`] is set when it is put to use.
        fn new(arrivals: &Arrivals, ctx: &Context) -> Result<Self, String> {
            let options = WorkerOptions::new();
            options.set_type(WorkerType::Module);
            let worker = Worker::new_with_options("./pyodide_worker.js", &options)
                .map_err(|e| format!("cannot start a web worker: {e:?}"))?;
            let generation = Rc::new(Cell::new(0));
            let failed = Rc::new(Cell::new(false));
            let (to, context) = (arrivals.clone(), ctx.clone());
            let (current, broken) = (generation.clone(), failed.clone());
            let memory = Rc::new(Cell::new(None));
            let size = memory.clone();
            let on_message = Closure::new(move |message: MessageEvent| {
                // A number is the memory it uses, anything else an event.
                if let Some(bytes) = message.data().as_f64() {
                    size.set(Some(bytes as u64));
                    return;
                }
                if current.get() == 0 {
                    broken.set(true);
                    return;
                }
                // A line of the protocol, with bytes following it as a pair.
                let data = message.data();
                let (line, bytes) = match data.dyn_ref::<Array>() {
                    Some(pair) => (pair.get(0), pair.get(1).dyn_into::<Uint8Array>().ok()),
                    None => (data, None),
                };
                let mut event = line
                    .as_string()
                    .ok_or_else(|| "unexpected message".to_owned())
                    .and_then(|line| {
                        serde_json::from_str::<Event>(&line).map_err(|e| e.to_string())
                    });
                if let (Ok(event), Some(bytes)) = (&mut event, bytes) {
                    event.attach(bytes.to_vec());
                }
                arrive(&to, &context, Arrival::Event(current.get(), event));
            });
            let (to, context) = (arrivals.clone(), ctx.clone());
            let (current, broken) = (generation.clone(), failed.clone());
            let on_error = Closure::new(move |error: ErrorEvent| {
                if current.get() == 0 {
                    broken.set(true);
                    return;
                }
                let error = format!("the web worker failed: {}", error.message());
                arrive(&to, &context, Arrival::Event(current.get(), Err(error)));
            });
            worker.set_onmessage(Some(on_message.as_ref().unchecked_ref()));
            worker.set_onerror(Some(on_error.as_ref().unchecked_ref()));
            Ok(Self {
                generation,
                failed,
                memory,
                worker,
                _on_message: on_message,
                _on_error: on_error,
            })
        }

        /// Gives it the sources: to import them (`"start"`), or only to get ready
        /// for what they import (`"prepare"`).
        fn load(&self, step: &str, bundle: &Bundle) -> Result<(), String> {
            let sources = bundle.sources.as_ref().map_err(Clone::clone)?;
            let message = serde_json::json!({
                "step": step,
                "sources": sources,
                "version": bundle.version,
            });
            let message = js_sys::JSON::parse(&message.to_string())
                .map_err(|e| format!("cannot pass on the sources: {e:?}"))?;
            self.post(&message)
        }

        fn post(&self, message: &JsValue) -> Result<(), String> {
            self.worker
                .post_message(message)
                .map_err(|e| format!("cannot reach the web worker: {e:?}"))
        }
    }

    /// Computes the browser nodes of what the server says, in a [`PyWorker`].
    #[derive(Default)]
    struct Browser {
        follower: Follower,
        /// The workers, by generation: that of the file shown and of the others.
        workers: BTreeMap<u64, PyWorker>,
        /// Ready to take over, see [`Action::Prepare`].
        spare: Option<PyWorker>,
        /// What a worker was last given.
        bundle: Option<Bundle>,
        arrivals: Arrivals,
        /// To be asked once the server can be reached.
        deferred: Vec<Wanted>,
    }

    impl Browser {
        /// Deals with what arrived and does what is to be done; what needs the
        /// server waits while it is `offline`.
        fn update(&mut self, ctx: &Context, offline: bool) {
            let arrivals = std::mem::take(&mut *self.arrivals.borrow_mut());
            for arrival in arrivals {
                match arrival {
                    Arrival::Event(generation, event) => {
                        let now = ctx.input(|i| i.time);
                        self.follower.event(generation, event, now);
                    }
                    Arrival::Data(generation, run, reply) => {
                        self.follower.fetched(generation, run, reply);
                    }
                    Arrival::Bundle(generation, bundle) => self.start(generation, bundle),
                    Arrival::Unanswered(wanted) => self.deferred.push(wanted),
                }
            }
            for action in self.follower.take_actions(ctx.input(|i| i.time)) {
                match action {
                    Action::Start { generation } => {
                        let spare = self.spare.take().filter(|s| !s.failed.get());
                        match spare.map_or_else(|| PyWorker::new(&self.arrivals, ctx), Ok) {
                            Ok(worker) => {
                                worker.generation.set(generation);
                                self.workers.insert(generation, worker);
                                self.deferred.push(Wanted::Bundle(generation));
                            }
                            Err(error) => self.follower.event(generation, Err(error), 0.0),
                        }
                        ctx.request_repaint();
                    }
                    Action::Prepare => self.prepare(ctx),
                    Action::DropSpare => self.spare = None,
                    // Right away: it may still be computing.
                    Action::Stop { generation } => {
                        self.workers.remove(&generation);
                    }
                    Action::Send {
                        generation,
                        request,
                    } => {
                        let Some(worker) = self.workers.get(&generation) else {
                            continue;
                        };
                        let line = serde_json::to_string(&request).expect("serializable");
                        if let Err(error) = worker.post(&JsValue::from_str(&line)) {
                            self.follower.event(generation, Err(error), 0.0);
                            ctx.request_repaint();
                        }
                    }
                    Action::Fetch { generation, run } => {
                        self.deferred.push(Wanted::Data(generation, run));
                    }
                }
            }
            if !offline {
                for wanted in std::mem::take(&mut self.deferred) {
                    self.ask(wanted, ctx);
                }
            }
        }

        fn ask(&self, wanted: Wanted, ctx: &Context) {
            let (to, ctx) = (self.arrivals.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let arrival = match wanted {
                    Wanted::Bundle(generation) => {
                        let bundle = fetch_json("/browser", None, false).await;
                        Arrival::Bundle(generation, bundle)
                    }
                    Wanted::Data(generation, run) => {
                        let body =
                            serde_json::to_string(&ExportQuery { run }).expect("serializable");
                        let reply = fetch_json("/data", Some(body), true).await;
                        Arrival::Data(generation, run, reply)
                    }
                };
                // Asked again later, rather than failing.
                let arrival = if LOST.get() {
                    Arrival::Unanswered(wanted)
                } else {
                    arrival
                };
                arrive(&to, &ctx, arrival);
            });
        }

        fn prepare(&mut self, ctx: &Context) {
            let Some(bundle) = &self.bundle else { return };
            if self.spare.as_ref().is_some_and(|s| !s.failed.get()) {
                return;
            }
            // Without one, the next start just takes longer.
            self.spare = PyWorker::new(&self.arrivals, ctx)
                .and_then(|spare| spare.load("prepare", bundle).map(|()| spare))
                .ok();
        }

        fn start(&mut self, generation: u64, bundle: Result<Bundle, String>) {
            let Some(worker) = self.workers.get(&generation) else {
                return;
            };
            // The sources of another graph, which the server shows by now: the
            // follower drops this worker.
            let version = self.follower.graph_version(generation);
            if bundle
                .as_ref()
                .is_ok_and(|b| Some(b.graph_version) != version)
            {
                return;
            }
            let started = bundle.and_then(|bundle| {
                worker.load("start", &bundle)?;
                self.bundle = Some(bundle);
                Ok(())
            });
            if let Err(error) = started {
                // The time only matters for progress.
                self.follower.event(generation, Err(error), 0.0);
            }
        }
    }

    type Server = Rc<RefCell<Connection>>;
    /// Batches of the server's log not yet handed to the app.
    type Logs = Rc<RefCell<Vec<LogBatch>>>;
    type Runs = Rc<RefCell<Vec<RunBatch>>>;

    /// The stream of events of the server, which says what to show. Dropping it
    /// closes it.
    struct Events {
        source: EventSource,
        // Kept alive as long as the source.
        _listeners: [Closure<dyn FnMut(MessageEvent)>; 4],
        _on_open: Closure<dyn FnMut()>,
        _on_error: Closure<dyn FnMut()>,
        /// The stream broke: it is to be opened anew.
        failed: Rc<Cell<bool>>,
    }

    impl Drop for Events {
        fn drop(&mut self) {
            self.source.close();
        }
    }

    impl Events {
        fn open(
            server: &Server,
            logs: &Logs,
            runs: &Runs,
            opened: &Rc<Cell<bool>>,
            client: u64,
            ctx: &Context,
        ) -> Result<Self, JsValue> {
            let source = EventSource::new(&format!("./events?client={client}"))?;

            let (to, context) = (logs.clone(), ctx.clone());
            let on_log = Closure::new(move |event: MessageEvent| {
                let json = event.data().as_string().unwrap_or_default();
                match serde_json::from_str(&json) {
                    Ok(batch) => to.borrow_mut().push(batch),
                    Err(error) => {
                        let error = error.to_string().into();
                        web_sys::console::warn_2(&"cannot read the log:".into(), &error);
                    }
                }
                context.request_repaint();
            });
            source.add_event_listener_with_callback(LOG_EVENT, on_log.as_ref().unchecked_ref())?;

            let (to, context) = (runs.clone(), ctx.clone());
            let on_runs = Closure::new(move |event: MessageEvent| {
                let json = event.data().as_string().unwrap_or_default();
                match serde_json::from_str(&json) {
                    Ok(batch) => to.borrow_mut().push(batch),
                    Err(error) => {
                        let error = error.to_string().into();
                        web_sys::console::warn_2(&"cannot read the runs:".into(), &error);
                    }
                }
                context.request_repaint();
            });
            source
                .add_event_listener_with_callback(RUNS_EVENT, on_runs.as_ref().unchecked_ref())?;

            let (to, context) = (server.clone(), ctx.clone());
            let on_snapshot = Closure::new(move |event: MessageEvent| {
                if RELOADING.get() {
                    return;
                }
                let json = event.data().as_string().unwrap_or_default();
                match Snapshot::from_json(&json) {
                    Ok(snapshot) => to.borrow_mut().receive(snapshot, seconds()),
                    Err(error) => to.borrow_mut().fail(error.to_string()),
                }
                context.request_repaint();
            });
            source.set_onmessage(Some(on_snapshot.as_ref().unchecked_ref()));

            let context = ctx.clone();
            let on_commit = Closure::new(move |event: MessageEvent| {
                if let Some(commit) = event.data().as_string() {
                    compare_commit(&commit);
                    context.request_repaint();
                }
            });
            source.add_event_listener_with_callback(
                COMMIT_EVENT,
                on_commit.as_ref().unchecked_ref(),
            )?;

            // Online again is only what the snapshot following says.
            let context = ctx.clone();
            let opened = opened.clone();
            let on_open = Closure::new(move || {
                opened.set(true);
                context.request_repaint();
            });
            source.set_onopen(Some(on_open.as_ref().unchecked_ref()));

            let failed = Rc::new(Cell::new(false));
            let (broken, context) = (failed.clone(), ctx.clone());
            let on_error = Closure::new(move || {
                broken.set(true);
                context.request_repaint();
            });
            source.set_onerror(Some(on_error.as_ref().unchecked_ref()));

            Ok(Self {
                source,
                _listeners: [on_snapshot, on_commit, on_log, on_runs],
                _on_open: on_open,
                _on_error: on_error,
                failed,
            })
        }
    }

    /// Talks to the plexure server, which holds the session.
    #[derive(Default)]
    struct ServerBackend {
        browser: Browser,
        server: Server,
        /// Of the graph shown.
        graph_version: u64,
        logs: Logs,
        runs: Runs,
        /// Opened when first polled.
        events: Option<Events>,
        /// Set whenever the events are connected, anew too.
        opened: Rc<Cell<bool>>,
        /// See [`Self::client`].
        client: Option<u64>,
        /// What is in view, and the graph that is of.
        demand: Option<(u64, BTreeSet<String>, BTreeSet<String>)>,
        /// When to open the events; `None` right away.
        reopen_at: Option<f64>,
        /// How often they were opened again without hearing from the server.
        attempts: i32,
        /// A check for changes of the file is underway.
        checking: Rc<Cell<bool>>,
        /// Looks for changes of the file, unless they are ignored.
        watcher: Option<Watcher>,
        /// Page answers not yet handed to the app.
        pages: Rc<RefCell<Vec<Page>>>,
        /// Image answers not yet handed to the app.
        images: Rc<RefCell<Vec<ImageData>>>,
        /// Frames of interactive plots not yet handed to the app.
        frames: Rc<RefCell<Vec<FrameData>>>,
        /// Parts of structured results not yet handed to the app.
        values: Rc<RefCell<Vec<ValueData>>>,
        plugin: Rc<RefCell<Vec<PluginData>>>,
        plugin_all: Rc<RefCell<Vec<PluginAllData>>>,
        /// Directory listings not yet handed to the app.
        listings: Rc<RefCell<Vec<Listing>>>,
        /// Docstrings of files not yet handed to the app.
        file_docs: Rc<RefCell<Vec<FileDoc>>>,
        /// Searches for files, not yet handed to the app.
        searches: Rc<RefCell<Vec<Search>>>,
        /// Directories to choose a root from, not yet handed to the app.
        folders: Rc<RefCell<Vec<Folders>>>,
        paths: Rc<RefCell<Vec<PathListing>>>,
        /// The server's latest answer about memory, not yet handed to the app.
        stats: Rc<RefCell<Option<Stats>>>,
        /// The server answered about memory before.
        stats_answered: Rc<Cell<bool>>,
    }

    /// A timer of the browser which looks for changes of the file, until dropped.
    struct Watcher {
        on_change: OnChange,
        timer: i32,
        _tick: Closure<dyn FnMut()>,
    }

    impl Drop for Watcher {
        fn drop(&mut self) {
            if let Some(window) = web_sys::window() {
                window.clear_interval_with_handle(self.timer);
            }
        }
    }

    /// Posts to `/check` or `/changes`, unless such a check is underway. What it
    /// finds is told by the events, which draw a frame.
    fn check(path: &'static str, checking: &Rc<Cell<bool>>, server: &Server, ctx: &Context) {
        if gone(server) || checking.replace(true) {
            return;
        }
        let (checking, server, ctx) = (checking.clone(), server.clone(), ctx.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let outcome = fetch_text(path, None, true).await;
            checking.set(false);
            if let Err(error) = outcome
                && !RELOADING.get()
            {
                if !gone(&server) {
                    server.borrow_mut().fail(error);
                }
                ctx.request_repaint();
            }
        });
    }

    /// Posts `query` and puts the answer, or what `failed` makes of an error, into
    /// `answers`. Nothing is asked of or said about a server which cannot be
    /// reached: the app asks again once it can.
    fn query<Q, A>(
        server: &Server,
        ctx: &Context,
        path: &'static str,
        query: Q,
        answers: Rc<RefCell<Vec<A>>>,
        failed: fn(Q, String) -> A,
    ) where
        Q: serde::Serialize + Clone + 'static,
        A: serde::de::DeserializeOwned + 'static,
    {
        if gone(server) {
            return;
        }
        let (server, ctx) = (server.clone(), ctx.clone());
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::to_string(&query).expect("serializable");
            let query = query.clone();
            let answer = fetch_text(path, Some(body), true)
                .await
                .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()));
            if answer.is_err() && gone(&server) {
                ctx.request_repaint();
                return;
            }
            let answer = answer.unwrap_or_else(|error| failed(query, error));
            answers.borrow_mut().push(answer);
            ctx.request_repaint();
        });
    }

    impl ServerBackend {
        /// Posts to `path`, which answers with a snapshot.
        fn request(&mut self, path: &'static str, body: Option<String>, ctx: &Context) {
            if gone(&self.server) {
                return;
            }
            let (server, ctx) = (self.server.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let outcome = fetch(path, body, true).await;
                // The page is going away: do not act on what the new server says.
                if RELOADING.get() {
                    return;
                }
                match outcome {
                    Ok(snapshot) => server.borrow_mut().receive(snapshot, seconds()),
                    // Said by being offline.
                    Err(_) if gone(&server) => {}
                    Err(error) => server.borrow_mut().fail(error),
                }
                ctx.request_repaint();
            });
        }

        /// What tells this page apart from others.
        fn client(&mut self) -> u64 {
            *self
                .client
                .get_or_insert_with(|| (js_sys::Math::random() * (1_u64 << 52) as f64) as u64)
        }

        /// Tells the server what is in view.
        fn post_demand(&mut self, ctx: &Context) {
            let Some((graph_version, nodes, debug)) = self.demand.clone() else {
                return;
            };
            let demand = Demand {
                client: self.client(),
                graph_version,
                nodes,
                debug,
            };
            let body = serde_json::to_string(&demand).expect("serializable");
            self.request("/demand", Some(body), ctx);
        }

        /// Posts something to do with a node of the graph shown.
        fn node_action(&mut self, path: &'static str, node: NodeId, ctx: &Context) {
            let action = NodeAction {
                graph_version: self.graph_version,
                node,
            };
            let body = serde_json::to_string(&action).expect("serializable");
            self.request(path, Some(body), ctx);
        }

        /// Opens the stream of events, again if need be. A broken one means that
        /// the server cannot be reached, as does a request without an answer: the
        /// stream is then all that is tried, less and less often.
        fn listen(&mut self, ctx: &Context) {
            let now = seconds();
            let broken = self
                .events
                .as_ref()
                .is_some_and(|e| e.failed.get() || e.source.ready_state() == EventSource::CLOSED);
            if LOST.replace(false) || broken {
                self.server.borrow_mut().disconnect();
                // Closed, so that the browser does not retry on its own.
                self.events = None;
                self.retry_later(now);
            }
            if !self.server.borrow().offline() {
                self.attempts = 0;
            }
            if self.events.is_some() {
                return;
            }
            if let Some(at) = self.reopen_at.filter(|&at| now < at) {
                ctx.request_repaint_after(std::time::Duration::from_secs_f64(at - now));
                return;
            }
            self.reopen_at = None;
            let client = self.client();
            match Events::open(
                &self.server,
                &self.logs,
                &self.runs,
                &self.opened,
                client,
                ctx,
            ) {
                Ok(events) => self.events = Some(events),
                Err(error) => {
                    web_sys::console::warn_2(&"cannot listen to the server:".into(), &error);
                    self.server.borrow_mut().disconnect();
                    self.retry_later(now);
                    ctx.request_repaint();
                }
            }
        }

        fn retry_later(&mut self, now: f64) {
            if self.reopen_at.is_none() {
                let delay = REOPEN_AFTER * 2.0_f64.powi(self.attempts);
                self.reopen_at = Some(now + delay.min(REOPEN_AFTER_MOST));
                self.attempts = self.attempts.saturating_add(1).min(8);
            }
        }
    }

    impl Backend for ServerBackend {
        fn computes_in_browser(&self) -> bool {
            true
        }

        fn offline(&self) -> bool {
            self.server.borrow().offline()
        }

        fn set_pyodide(&mut self, ctx: &Context, mode: PyodideMode) {
            let body = serde_json::to_string(&SetPyodide { mode }).expect("serializable");
            self.request("/pyodide-mode", Some(body), ctx);
        }

        fn reload(&mut self, ctx: &Context) {
            self.request("/reload", None, ctx);
        }

        fn watch(&mut self, ctx: &Context, on_change: OnChange) {
            // Nothing to ask: looked for again as soon as there is.
            let on_change = if self.offline() {
                OnChange::Ignore
            } else {
                on_change
            };
            let watched = self
                .watcher
                .as_ref()
                .map_or(OnChange::Ignore, |w| w.on_change);
            if watched == on_change {
                return;
            }
            self.watcher = None;
            let path = match on_change {
                OnChange::Ignore => return,
                OnChange::Highlight => "/changes",
                OnChange::Reload => "/check",
            };
            let (checking, server) = (self.checking.clone(), self.server.clone());
            let context = ctx.clone();
            let tick = Closure::<dyn FnMut()>::new(move || {
                check(path, &checking, &server, &context);
            });
            let millis = (WATCH_INTERVAL * 1000.0) as i32;
            let timer = web_sys::window().and_then(|window| {
                let function = tick.as_ref().unchecked_ref();
                window
                    .set_interval_with_callback_and_timeout_and_arguments_0(function, millis)
                    .ok()
            });
            // The first time right away.
            check(path, &self.checking, &self.server, ctx);
            self.watcher = timer.map(|timer| Watcher {
                on_change,
                timer,
                _tick: tick,
            });
        }

        fn restore(&mut self, ctx: &Context, restore: Restore) {
            let body = serde_json::to_string(&restore).expect("serializable");
            self.request("/restore", Some(body), ctx);
        }

        fn cancel(&mut self, ctx: &Context, run: u64) {
            let body = serde_json::to_string(&RunAction { run }).expect("serializable");
            self.request("/cancel", Some(body), ctx);
        }

        fn confirm(&mut self, ctx: &Context, run: u64) {
            // This browser tab's own.
            if is_browser_run(run) {
                self.browser.follower.confirm(run);
                ctx.request_repaint();
                return;
            }
            let body = serde_json::to_string(&RunAction { run }).expect("serializable");
            self.request("/confirm", Some(body), ctx);
        }

        fn resume(&mut self, ctx: &Context, node: NodeId) {
            // A browser node is computed here, with what the server computes for it.
            self.browser.follower.resume(node);
            self.node_action("/resume", node, ctx);
        }

        fn demand(
            &mut self,
            ctx: &Context,
            graph_version: u64,
            nodes: &BTreeSet<String>,
            debug: &BTreeSet<String>,
        ) {
            self.browser.follower.set_demand(nodes);
            self.browser.follower.set_debug(debug);
            self.demand = Some((graph_version, nodes.clone(), debug.clone()));
            self.post_demand(ctx);
        }

        fn recompute(&mut self, ctx: &Context, node: NodeId) {
            // This browser tab's own results.
            if self.browser.follower.recompute(node) {
                // Done on the next frame.
                ctx.request_repaint();
                return;
            }
            self.node_action("/recompute", node, ctx);
        }

        fn clear_results(&mut self, ctx: &Context, node: NodeId) {
            // Also for browser nodes: all browser tabs follow the server.
            self.node_action("/clear", node, ctx);
        }

        fn reset_parameters(&mut self, ctx: &Context) {
            self.request("/reset", None, ctx);
        }

        fn select_row(&mut self, ctx: &Context, row: RowQuery) {
            let action = SelectRow {
                graph_version: self.graph_version,
                row,
            };
            let body = serde_json::to_string(&action).expect("serializable");
            self.request("/select", Some(body), ctx);
        }

        fn unselect(&mut self, ctx: &Context, table: TableRef) {
            let action = Unselect {
                graph_version: self.graph_version,
                table,
            };
            let body = serde_json::to_string(&action).expect("serializable");
            self.request("/unselect", Some(body), ctx);
        }

        fn annotate(&mut self, ctx: &Context, edit: Edit) {
            let action = AnnotateRequest {
                graph_version: self.graph_version,
                edit,
            };
            let body = serde_json::to_string(&action).expect("serializable");
            self.request("/annotate", Some(body), ctx);
        }

        fn set_parameter(&mut self, ctx: &Context, key: ParamKey, text: Option<String>) {
            let body = serde_json::to_string(&SetParameter { key, text }).expect("serializable");
            self.request("/parameter", Some(body), ctx);
        }

        fn request_page(&mut self, ctx: &Context, q: PageQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.page(q);
                // Sent on the next frame.
                ctx.request_repaint();
                return;
            }
            query(
                &self.server,
                ctx,
                "/table",
                q,
                self.pages.clone(),
                |query, error| Page {
                    query,
                    rows: Err(error),
                    marked: None,
                    outdated: Vec::new(),
                },
            );
        }

        fn request_image(&mut self, ctx: &Context, q: ImageQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.image(q);
                // Sent on the next frame.
                ctx.request_repaint();
                return;
            }
            if gone(&self.server) {
                return;
            }
            let (server, images, ctx) = (self.server.clone(), self.images.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let answer = fetch_image(&q).await;
                if answer.is_err() && gone(&server) {
                    ctx.request_repaint();
                    return;
                }
                let answer = answer.unwrap_or_else(|error| ImageData {
                    query: q,
                    content: Err(error),
                });
                images.borrow_mut().push(answer);
                ctx.request_repaint();
            });
        }

        fn request_frame(&mut self, ctx: &Context, q: InteractQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.interact(q);
                // Sent right away: waiting for the next frame would cost one.
                let offline = self.offline();
                self.browser.update(ctx, offline);
                ctx.request_repaint();
                return;
            }
            if gone(&self.server) {
                return;
            }
            let (server, frames, ctx) = (self.server.clone(), self.frames.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let answer = fetch_frame(&q).await;
                if answer.is_err() && gone(&server) {
                    ctx.request_repaint();
                    return;
                }
                let answer = answer.unwrap_or_else(|error| FrameData::new(&q, Err(error)));
                frames.borrow_mut().push(answer);
                ctx.request_repaint();
            });
        }

        fn poll_frames(&mut self, _: &Context) -> Vec<FrameData> {
            let mut frames = std::mem::take(&mut *self.frames.borrow_mut());
            frames.extend(self.browser.follower.take_frames());
            frames
        }

        fn request_value(&mut self, ctx: &Context, q: ValueQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.value(q);
                // Sent on the next frame.
                ctx.request_repaint();
                return;
            }
            query(
                &self.server,
                ctx,
                "/value",
                q,
                self.values.clone(),
                |query, error| ValueData {
                    query,
                    page: Err(error),
                },
            );
        }

        fn poll_values(&mut self, _: &Context) -> Vec<ValueData> {
            let mut values = std::mem::take(&mut *self.values.borrow_mut());
            values.extend(self.browser.follower.take_values());
            values
        }

        /// Browsers run no plugins, so these are the server's.
        fn request_plugin(&mut self, ctx: &Context, q: PluginQuery) {
            if gone(&self.server) {
                return;
            }
            let (server, answers, ctx) = (self.server.clone(), self.plugin.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let reply = fetch_plugin(&q).await;
                if reply.is_err() && gone(&server) {
                    ctx.request_repaint();
                    return;
                }
                let reply = reply.unwrap_or_else(PluginReply::failed);
                answers.borrow_mut().push(PluginData { query: q, reply });
                ctx.request_repaint();
            });
        }

        fn poll_plugin(&mut self, _: &Context) -> Vec<PluginData> {
            std::mem::take(&mut *self.plugin.borrow_mut())
        }

        fn request_plugin_all(&mut self, ctx: &Context, q: PluginAllQuery) {
            let answers = self.plugin_all.clone();
            query(
                &self.server,
                ctx,
                "/plugin-all",
                q,
                answers,
                |query, error| PluginAllData {
                    query,
                    content: Err(error),
                },
            );
        }

        fn poll_plugin_all(&mut self, _: &Context) -> Vec<PluginAllData> {
            std::mem::take(&mut *self.plugin_all.borrow_mut())
        }

        fn shutdown(&mut self, ctx: &Context, file: String) {
            let body = serde_json::to_string(&Shutdown { file }).expect("serializable");
            self.request("/shutdown", Some(body), ctx);
        }

        fn request_stats(&mut self, ctx: &Context) {
            let (stats, ctx) = (self.stats.clone(), ctx.clone());
            let answered = self.stats_answered.clone();
            let memory = |worker: Option<&PyWorker>| {
                let worker = worker.filter(|w| !w.failed.get())?;
                worker.memory.get()
            };
            let pyodide = self
                .browser
                .workers
                .values()
                .filter_map(|w| memory(Some(w)))
                .reduce(u64::saturating_add);
            let pyodide_spare = memory(self.browser.spare.as_ref());
            let by_file: BTreeMap<String, u64> = self
                .browser
                .follower
                .workers()
                .into_iter()
                .filter_map(|(file, generation)| {
                    Some((file, memory(self.browser.workers.get(&generation))?))
                })
                .collect();
            let offline = gone(&self.server);
            wasm_bindgen_futures::spawn_local(async move {
                // Failures show as the server's part being unknown.
                let answer = match offline {
                    true => None,
                    false => fetch_text("/stats", None, false).await.ok(),
                };
                let server = answer
                    .and_then(|t| serde_json::from_str::<Stats>(&t).ok())
                    .unwrap_or_default();
                let mut sessions = server.sessions.clone();
                for session in &mut sessions {
                    session.pyodide = by_file.get(&session.file).copied();
                }
                *stats.borrow_mut() = Some(Stats {
                    sessions,
                    browser: Some(browser_memory()),
                    pyodide,
                    pyodide_spare,
                    ..server
                });
                // Later ones wait for the next frame, one is due every second: asking
                // for more would keep the UI from idling at that.
                if !answered.replace(true) {
                    ctx.request_repaint();
                }
            });
        }

        fn poll_stats(&mut self, _: &Context) -> Option<Stats> {
            self.stats.borrow_mut().take()
        }

        fn set_theme(&mut self, ctx: &Context, dark: bool) {
            let body = serde_json::to_string(&SetTheme { dark }).expect("serializable");
            self.request("/theme", Some(body), ctx);
        }

        fn open_file(&mut self, ctx: &Context, file: String) {
            let body = serde_json::to_string(&OpenFile { file }).expect("serializable");
            self.request("/open", Some(body), ctx);
        }

        fn list_dir(&mut self, ctx: &Context, q: DirQuery) {
            query(
                &self.server,
                ctx,
                "/files",
                q,
                self.listings.clone(),
                |query, error| Listing {
                    query,
                    entries: Err(error),
                },
            );
        }

        fn poll_listings(&mut self, _: &Context) -> Vec<Listing> {
            std::mem::take(&mut *self.listings.borrow_mut())
        }

        fn request_file_doc(&mut self, ctx: &Context, q: DocQuery) {
            query(
                &self.server,
                ctx,
                "/doc",
                q,
                self.file_docs.clone(),
                |query, _| FileDoc { query, doc: None },
            );
        }

        fn poll_file_docs(&mut self, _: &Context) -> Vec<FileDoc> {
            std::mem::take(&mut *self.file_docs.borrow_mut())
        }

        fn search_files(&mut self, ctx: &Context, q: SearchQuery) {
            query(
                &self.server,
                ctx,
                "/search",
                q,
                self.searches.clone(),
                |query, error| Search {
                    query,
                    found: Err(error),
                },
            );
        }

        fn poll_searches(&mut self, _: &Context) -> Vec<Search> {
            std::mem::take(&mut *self.searches.borrow_mut())
        }

        fn poll_images(&mut self, _: &Context) -> Vec<ImageData> {
            let mut images = std::mem::take(&mut *self.images.borrow_mut());
            images.extend(self.browser.follower.take_images());
            images
        }

        fn poll_pages(&mut self, _: &Context) -> Vec<Page> {
            let mut pages = std::mem::take(&mut *self.pages.borrow_mut());
            pages.extend(self.browser.follower.take_pages());
            pages
        }

        fn list_folders(&mut self, ctx: &Context, q: FolderQuery) {
            query(
                &self.server,
                ctx,
                "/folders",
                q,
                self.folders.clone(),
                |query, error| Folders {
                    path: query.path.clone(),
                    query,
                    parent: None,
                    entries: Err(error),
                },
            );
        }

        fn poll_folders(&mut self, _: &Context) -> Vec<Folders> {
            std::mem::take(&mut *self.folders.borrow_mut())
        }

        fn browse_paths(&mut self, ctx: &Context, q: PathQuery) {
            query(
                &self.server,
                ctx,
                "/browse",
                q,
                self.paths.clone(),
                |query, error| PathListing {
                    path: query.dir.clone(),
                    parent: None,
                    prefix: String::new(),
                    entries: Err(error),
                    incomplete: false,
                    query,
                },
            );
        }

        fn poll_paths(&mut self, _: &Context) -> Vec<PathListing> {
            std::mem::take(&mut *self.paths.borrow_mut())
        }

        fn forget_recent(&mut self, ctx: &Context, key: ParamKey, value: String) {
            let body = serde_json::to_string(&ForgetRecent { key, value }).expect("serializable");
            self.request("/forget", Some(body), ctx);
        }

        fn change_root(&mut self, ctx: &Context, root: String) {
            let body = serde_json::to_string(&ChangeRoot { root }).expect("serializable");
            self.request("/root", Some(body), ctx);
        }

        fn poll_logs(&mut self, _: &Context) -> Vec<LogUpdate> {
            let batches = std::mem::take(&mut *self.logs.borrow_mut());
            let mut updates: Vec<_> = batches.into_iter().map(LogUpdate::Server).collect();
            if let Some((replaces, records)) = self.browser.follower.take_logs() {
                updates.push(LogUpdate::Browser { records, replaces });
            }
            updates
        }

        fn clear_logs(&mut self, ctx: &Context) {
            self.browser.follower.clear_logs();
            if gone(&self.server) {
                return;
            }
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = fetch_text("/logs/clear", None, true).await {
                    web_sys::console::warn_1(&error.into());
                }
                ctx.request_repaint();
            });
        }

        fn poll_runs(&mut self, _: &Context) -> Vec<RunUpdate> {
            let batches = std::mem::take(&mut *self.runs.borrow_mut());
            let mut updates: Vec<_> = batches.into_iter().map(RunUpdate::Server).collect();
            if let Some((replaces, mut records)) = self.browser.follower.take_runs() {
                for record in &mut records {
                    record.started = time_of_day(record.duration_secs);
                }
                updates.push(RunUpdate::Browser { records, replaces });
            }
            updates
        }

        fn clear_runs(&mut self, ctx: &Context) {
            self.browser.follower.clear_runs();
            if gone(&self.server) {
                return;
            }
            let ctx = ctx.clone();
            wasm_bindgen_futures::spawn_local(async move {
                if let Err(error) = fetch_text("/runs/clear", None, true).await {
                    web_sys::console::warn_1(&error.into());
                }
                ctx.request_repaint();
            });
        }

        fn poll(&mut self, ctx: &Context) -> Option<Snapshot> {
            let now = ctx.input(|i| i.time);
            self.listen(ctx);
            // The server forgot what was in view if the connection was lost.
            if self.opened.replace(false) {
                self.post_demand(ctx);
            }
            {
                let mut server = self.server.borrow_mut();
                server.warn(MISMATCH.with_borrow(Clone::clone));
                if let Some(snapshot) = server.take(seconds()) {
                    self.graph_version = snapshot.graph_version;
                    self.browser.follower.follow(snapshot, now);
                }
            }
            let offline = self.offline();
            self.browser.update(ctx, offline);
            let follower = &mut self.browser.follower;
            follower.take_changed().then(|| {
                let mut snapshot = follower.snapshot(now);
                // Those of the browser.
                for run in snapshot.running.iter_mut().filter(|r| r.started.is_empty()) {
                    run.started = time_of_day(run.elapsed_secs);
                }
                snapshot
            })
        }
    }

    /// Wraps the app to mirror what it shows into `data-*` attributes of the canvas,
    /// which a canvas does not expose otherwise, for the browser tests (only if the
    /// page's address asks for it, see [`wants_mirror`]):
    /// `data-nodes`, `data-error`, `data-offline`, `data-on-change`, `data-pyodide`, `data-highlighting`,
    /// `data-dark`, the "Dark mode" button as `data-dark-pos`, the lines of the
    /// memory tooltip as `data-memory`,
    /// `data-reload-enabled`, `data-reload-highlighted`, the output
    /// table as `data-outputs` (JSON, node name to text), and the center of widgets
    /// (CSS pixels): the toolbar's as `data-reload-pos` / `data-settings-pos` (and,
    /// while the reload settings are open, `data-change-ignore-pos`, `-highlight-pos`
    /// and `-reload-pos`, and `data-pyodide-off-pos`, `-one-pos` and `-two-pos`) /
    /// `data-highlight-pos` (`x,y`)
    /// and the parameter fields' as `data-inputs` (JSON, label to `[x, y]`), with the
    /// entries of an open dropdown as `data-choices` (JSON, `label: option` to
    /// `[x, y]`). For data
    /// frames: the "Show table" buttons as `data-table-buttons` (JSON, node name to
    /// `[x, y]`) and the table tabs in view as `data-tables` (JSON, node name to the column
    /// header centers `headers` and the cell texts of the rows in view, `rows`). For
    /// images likewise: `data-image-buttons`, and `data-images` (JSON, node name to
    /// the `index` shown, its `size` `[width, height]`, where it is on screen
    /// `rect` `[x, y, width, height]` and the tooltip text `hover`). For structured
    /// results: the "Show value" buttons as `data-value-buttons` and the open trees
    /// as `data-values` (JSON, node name to the texts of the `rows` and where to
    /// click to open or close them, `toggles`, by label). Tables and images inside a
    /// tree are listed by their label, such as `node['a']`. Images also say the size
    /// an SVG was rendered at (`svg`) and whether they are of an earlier result
    /// (`updating`). Interactive plots also say their `plot` state: the navigation
    /// `mode`, how many `frames` arrived, matplotlib's `message` and the `error` of
    /// a callback. The tabs are `data-tabs`, and the controls in the bars of plot
    /// tabs `data-plot-settings` (JSON, label to `[x, y]`). For choosing
    /// files: the chosen one as `data-file`
    /// and the rows of the file browser as `data-files` (JSON, path to
    /// `[x, y]`; directories end in `/`).
    struct WebApp {
        app: PlexureApp,
        canvas: HtmlCanvasElement,
        /// Whether to do so, which is work for every frame.
        mirrored: bool,
    }

    impl WebApp {
        fn mirror(&self) {
            let app = &self.app;
            let bar = app.toolbar_rects();
            let set = |name: &str, value: Option<String>| {
                let _ = match value {
                    Some(v) => self.canvas.set_attribute(name, &v),
                    None => self.canvas.remove_attribute(name),
                };
            };
            let pos = |r: eframe::egui::Rect| format!("{},{}", r.center().x, r.center().y);
            let outputs: BTreeMap<_, _> = app.output_texts().into_iter().collect();
            let inputs: BTreeMap<_, _> = app
                .input_rects()
                .iter()
                .map(|(label, r)| (label, [r.center().x, r.center().y]))
                .collect();
            let choices: BTreeMap<_, _> = app
                .choice_rects()
                .iter()
                .map(|(entry, r)| (entry, [r.center().x, r.center().y]))
                .collect();
            set("data-choices", serde_json::to_string(&choices).ok());
            let buttons: BTreeMap<_, _> = app
                .table_button_rects()
                .iter()
                .map(|(node, r)| (node, [r.center().x, r.center().y]))
                .collect();
            let tables: BTreeMap<_, _> = app
                .shown_tables()
                .into_iter()
                .map(|t| {
                    let headers: BTreeMap<_, _> = t
                        .headers
                        .iter()
                        .map(|(name, r)| (name.clone(), [r.center().x, r.center().y]))
                        .collect();
                    (
                        t.node,
                        serde_json::json!({"headers": headers, "rows": t.rows}),
                    )
                })
                .collect();
            let image_buttons: BTreeMap<_, _> = app
                .image_button_rects()
                .iter()
                .map(|(node, r)| (node, [r.center().x, r.center().y]))
                .collect();
            let images: BTreeMap<_, _> = app
                .shown_images()
                .into_iter()
                .map(|i| {
                    let r = i.image_rect;
                    let value = serde_json::json!({
                        "index": i.index,
                        "size": i.size,
                        "rect": [r.min.x, r.min.y, r.width(), r.height()],
                        "hover": i.hover,
                        "svg": i.svg,
                        "updating": i.updating,
                        "plot": i.plot.map(|p| serde_json::json!({
                            "mode": p.mode,
                            "frames": p.frames,
                            "message": p.message,
                            "error": p.error,
                        })),
                    });
                    (i.node, value)
                })
                .collect();
            let centers = |rects: &[(String, eframe::egui::Rect)]| {
                let centers: BTreeMap<_, _> = rects
                    .iter()
                    .map(|(name, r)| (name.clone(), [r.center().x, r.center().y]))
                    .collect();
                serde_json::to_string(&centers).ok()
            };
            set("data-tabs", centers(app.tab_rects()));
            set("data-plot-settings", centers(app.setting_rects()));
            set("data-file", app.snapshot().file.clone());
            let files: BTreeMap<_, _> = app
                .file_rows()
                .iter()
                .map(|(path, r)| (path, [r.center().x, r.center().y]))
                .collect();
            set("data-files", serde_json::to_string(&files).ok());
            let value_buttons: BTreeMap<_, _> = app
                .value_button_rects()
                .iter()
                .map(|(node, r)| (node, [r.center().x, r.center().y]))
                .collect();
            let values: BTreeMap<_, _> = app
                .shown_values()
                .into_iter()
                .map(|v| {
                    let toggles: BTreeMap<_, _> = v
                        .toggles
                        .iter()
                        .map(|(label, r)| (label.clone(), [r.center().x, r.center().y]))
                        .collect();
                    (
                        v.node,
                        serde_json::json!({"rows": v.rows, "toggles": toggles}),
                    )
                })
                .collect();
            set(
                "data-value-buttons",
                serde_json::to_string(&value_buttons).ok(),
            );
            set("data-values", serde_json::to_string(&values).ok());
            set(
                "data-image-buttons",
                serde_json::to_string(&image_buttons).ok(),
            );
            set("data-images", serde_json::to_string(&images).ok());
            set("data-table-buttons", serde_json::to_string(&buttons).ok());
            set("data-tables", serde_json::to_string(&tables).ok());
            set("data-memory", Some(app.memory_lines().join("\n")));
            set(
                "data-nodes",
                Some(app.snapshot().graph.nodes().len().to_string()),
            );
            set("data-error", app.error().map(str::to_owned));
            set("data-offline", Some(app.offline().to_string()));
            let on_change = serde_json::to_value(app.on_change()).ok();
            set(
                "data-on-change",
                on_change.and_then(|c| c.as_str().map(str::to_owned)),
            );
            set("data-highlighting", Some(app.highlighting().to_string()));
            set("data-dark", app.dark().map(|d| d.to_string()));
            set("data-dark-pos", Some(pos(bar.dark)));
            set("data-outputs", serde_json::to_string(&outputs).ok());
            set("data-inputs", serde_json::to_string(&inputs).ok());
            set("data-reload-pos", Some(pos(bar.reload)));
            let shown = |r: eframe::egui::Rect| (r != eframe::egui::Rect::ZERO).then(|| pos(r));
            set("data-settings-pos", Some(pos(bar.settings)));
            set("data-change-ignore-pos", shown(bar.on_change[0]));
            set("data-change-highlight-pos", shown(bar.on_change[1]));
            set("data-change-reload-pos", shown(bar.on_change[2]));
            set("data-pyodide-off-pos", shown(bar.pyodide[0]));
            set("data-pyodide-one-pos", shown(bar.pyodide[1]));
            set("data-pyodide-two-pos", shown(bar.pyodide[2]));
            let mode = serde_json::to_value(app.pyodide_mode()).ok();
            set(
                "data-pyodide",
                mode.and_then(|m| m.as_str().map(str::to_owned)),
            );
            let toggles = app.highlight_button_rects();
            let highlight_pos = toggles.iter().find(|(name, _)| name == "graph highlight");
            set(
                "data-highlight-pos",
                highlight_pos.map(|&(_, rect)| pos(rect)),
            );
            let enabled = app.on_change() != OnChange::Reload;
            set("data-reload-enabled", Some(enabled.to_string()));
            set(
                "data-reload-highlighted",
                Some(app.reload_needed().to_string()),
            );
        }
    }

    impl eframe::App for WebApp {
        fn ui(&mut self, ui: &mut eframe::egui::Ui, frame: &mut eframe::Frame) {
            self.app.ui(ui, frame);
            if self.mirrored {
                self.mirror();
            }
            if let Some(document) = web_sys::window().and_then(|w| w.document()) {
                let title = window_title(self.app.snapshot());
                if document.title() != title {
                    document.set_title(&title);
                }
            }
        }
    }

    /// Starts the app on the canvas element with the given id, showing the state of
    /// the server's session (JSON of a `Snapshot`, as served at `/state.json`; no
    /// state shows an empty graph).
    #[wasm_bindgen]
    pub async fn start(canvas_id: String, state_json: Option<String>) -> Result<(), JsValue> {
        plexure_ext::register();
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id(&canvas_id))
            .ok_or_else(|| JsValue::from_str(&format!("no element with id `{canvas_id}`")))?
            .dyn_into::<HtmlCanvasElement>()?;

        let app = match state_json {
            Some(json) => {
                let entries = stored().await;
                let mut backend = ServerBackend::default();
                let snapshot = match Snapshot::from_json(&json) {
                    Ok(snapshot) => {
                        let server = &mut backend.server.borrow_mut();
                        server.receive(snapshot.clone(), seconds());
                        snapshot
                    }
                    Err(e) => Snapshot {
                        error: Some(format!("invalid state: {e}")),
                        ..Snapshot::default()
                    },
                };
                backend.browser.follower.follow(snapshot.clone(), 0.0);
                let app = PlexureApp::from_snapshot(snapshot)
                    .with_plugins(plexure_ext::ui_plugins())
                    .with_backend(backend);
                match entries {
                    Some(entries) => app.with_store(entries, BrowserStore),
                    None => app,
                }
            }
            None => PlexureApp::default().with_plugins(plexure_ext::ui_plugins()),
        };

        let mirrored = web_sys::window()
            .and_then(|w| w.location().search().ok())
            .is_some_and(|query| wants_mirror(&query));
        eframe::WebRunner::new()
            .start(
                canvas.clone(),
                eframe::WebOptions::default(),
                Box::new(move |_cc| {
                    Ok(Box::new(WebApp {
                        app,
                        canvas,
                        mirrored,
                    }))
                }),
            )
            .await
    }
}
