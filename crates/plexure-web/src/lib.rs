//! WebAssembly entry point: runs the plexure UI inside a `<canvas>`.

#[cfg(target_arch = "wasm32")]
mod web {
    use eframe::egui::Context;
    use plexure_core::{
        Action, BrowserMemory, Bundle, COMMIT, COMMIT_HEADER, DataReply, DirQuery, Event,
        ExportQuery, Follower, ImageData, ImageQuery, Listing, OpenFile, Page, PageAction,
        PageQuery, ParamKey, Restore, SCHEMA_VERSION, SetParameter, SetTheme, Snapshot, Stats,
        ValueData, ValueQuery, is_browser_run, page_action, wants_mirror,
    };
    use plexure_ui::{Backend, PlexureApp, Store, window_title};
    use std::cell::{Cell, RefCell};
    use std::collections::BTreeMap;
    use std::rc::Rc;
    use wasm_bindgen::prelude::*;
    use wasm_bindgen_futures::JsFuture;
    use web_sys::{
        ErrorEvent, Headers, HtmlCanvasElement, MessageEvent, RequestInit, Response, Worker,
        WorkerOptions, WorkerType,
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

    /// Seconds between polls of the server's state.
    const POLL_INTERVAL: f64 = 0.2;

    /// Session storage key of the server commit the page was last reloaded for.
    const RELOADED_FOR: &str = "plexure-reloaded-for";

    thread_local! {
        /// The page is being reloaded.
        static RELOADING: Cell<bool> = const { Cell::new(false) };
        /// Set if the page does not match the server and reloading did not help.
        static MISMATCH: RefCell<Option<String>> = const { RefCell::new(None) };
    }

    /// Reloads the page if it was not built from the commit the server answering with
    /// `response` was. Returns whether it is being reloaded.
    fn check_commit(response: &Response) -> bool {
        if RELOADING.get() {
            return true;
        }
        // Answers without it (e.g. a proxy's while the server is down) say nothing.
        let Ok(Some(server)) = response.headers().get(COMMIT_HEADER) else {
            return false;
        };
        let window = web_sys::window();
        let storage = window.as_ref().and_then(|w| w.session_storage().ok()?);
        let reloaded_for = storage
            .as_ref()
            .and_then(|s| s.get_item(RELOADED_FOR).ok()?);
        let action = page_action(COMMIT, &server, reloaded_for.as_deref());
        // Only reload if it can be remembered, or it might never stop.
        let reloading = action == PageAction::Reload
            && storage.is_some_and(|s| s.set_item(RELOADED_FOR, &server).is_ok())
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

    /// Requests `path` and returns the text the server answers with.
    async fn fetch_text(path: &str, body: Option<String>, post: bool) -> Result<String, String> {
        let describe = |e: JsValue| format!("cannot reach the plexure server: {e:?}");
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
            .map_err(describe)?
            .dyn_into::<Response>()
            .map_err(describe)?;
        if check_commit(&response) {
            return Err("the plexure server was replaced, reloading the page".into());
        }
        if !response.ok() {
            return Err(format!(
                "the plexure server answered `{path}` with {} {}",
                response.status(),
                response.status_text()
            ));
        }
        let text = JsFuture::from(response.text().map_err(describe)?)
            .await
            .map_err(describe)?;
        Ok(text.as_string().unwrap_or_default())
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

    #[derive(Default)]
    struct Inbox {
        /// Number of the latest request whose answer was used, so that answers
        /// arriving out of order are dropped.
        answered: u64,
        /// The latest snapshot received.
        latest: Snapshot,
        new: bool,
        polling: bool,
    }

    /// What arrives for the [`Follower`] between frames.
    enum Arrival {
        /// From the worker of a generation; `Err` if it failed.
        Event(u64, Result<Event, String>),
        /// The server's answer to [`Action::Fetch`].
        Data(u64, u64, Result<DataReply, String>),
        /// The sources for the worker of a generation.
        Bundle(u64, Result<Bundle, String>),
    }

    type Arrivals = Rc<RefCell<Vec<Arrival>>>;

    fn arrive(arrivals: &Arrivals, ctx: &Context, arrival: Arrival) {
        arrivals.borrow_mut().push(arrival);
        ctx.request_repaint();
    }

    /// A web worker computing pyodide nodes, see `pyodide_worker.js`. Dropping it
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
                let event = message
                    .data()
                    .as_string()
                    .ok_or_else(|| "unexpected message".to_owned())
                    .and_then(|line| serde_json::from_str(&line).map_err(|e| e.to_string()));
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

    /// Computes the pyodide nodes of what the server says, in a [`PyWorker`].
    #[derive(Default)]
    struct Browser {
        follower: Follower,
        worker: Option<PyWorker>,
        /// Ready to take over, see [`Action::Prepare`].
        spare: Option<PyWorker>,
        /// What the worker was last given.
        bundle: Option<Bundle>,
        arrivals: Arrivals,
    }

    impl Browser {
        /// Deals with what arrived and does what is to be done.
        fn update(&mut self, ctx: &Context) {
            let arrivals = std::mem::take(&mut *self.arrivals.borrow_mut());
            for arrival in arrivals {
                match arrival {
                    Arrival::Event(generation, event) => self.follower.event(generation, event),
                    Arrival::Data(generation, run, reply) => {
                        self.follower.fetched(generation, run, reply);
                    }
                    Arrival::Bundle(generation, bundle) => self.start(generation, bundle),
                }
            }
            for action in self.follower.take_actions(ctx.input(|i| i.time)) {
                match action {
                    Action::Start { generation } => {
                        // Right away: the previous one may still be computing.
                        self.worker = None;
                        let spare = self.spare.take().filter(|s| !s.failed.get());
                        match spare.map_or_else(|| PyWorker::new(&self.arrivals, ctx), Ok) {
                            Ok(worker) => {
                                worker.generation.set(generation);
                                self.worker = Some(worker);
                                self.fetch_bundle(generation, ctx);
                            }
                            Err(error) => self.follower.event(generation, Err(error)),
                        }
                        ctx.request_repaint();
                    }
                    Action::Prepare => self.prepare(ctx),
                    Action::DropSpare => self.spare = None,
                    Action::Stop => {
                        self.worker = None;
                        self.spare = None;
                    }
                    Action::Send(request) => {
                        let Some(worker) = &self.worker else { continue };
                        let line = serde_json::to_string(&request).expect("serializable");
                        if let Err(error) = worker.post(&JsValue::from_str(&line)) {
                            self.follower.event(worker.generation.get(), Err(error));
                            ctx.request_repaint();
                        }
                    }
                    Action::Fetch { generation, run } => {
                        let (to, ctx) = (self.arrivals.clone(), ctx.clone());
                        wasm_bindgen_futures::spawn_local(async move {
                            let body = serde_json::to_string(&ExportQuery { run })
                                .expect("serializable");
                            let reply = fetch_json("/data", Some(body), true).await;
                            arrive(&to, &ctx, Arrival::Data(generation, run, reply));
                        });
                    }
                }
            }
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

        fn fetch_bundle(&self, generation: u64, ctx: &Context) {
            let (to, ctx) = (self.arrivals.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let bundle = fetch_json("/browser", None, false).await;
                arrive(&to, &ctx, Arrival::Bundle(generation, bundle));
            });
        }

        fn start(&mut self, generation: u64, bundle: Result<Bundle, String>) {
            let Some(worker) = &self.worker else { return };
            if worker.generation.get() != generation {
                return;
            }
            let started = bundle.and_then(|bundle| {
                worker.load("start", &bundle)?;
                self.bundle = Some(bundle);
                Ok(())
            });
            if let Err(error) = started {
                self.follower.event(generation, Err(error));
            }
        }
    }

    /// Talks to the plexure server, which holds the session.
    #[derive(Default)]
    struct ServerBackend {
        browser: Browser,
        inbox: Rc<RefCell<Inbox>>,
        sent: u64,
        last_poll: f64,
        /// Page answers not yet handed to the app.
        pages: Rc<RefCell<Vec<Page>>>,
        /// Image answers not yet handed to the app.
        images: Rc<RefCell<Vec<ImageData>>>,
        /// Parts of structured results not yet handed to the app.
        values: Rc<RefCell<Vec<ValueData>>>,
        /// Directory listings not yet handed to the app.
        listings: Rc<RefCell<Vec<Listing>>>,
        /// The server's latest answer about memory, not yet handed to the app.
        stats: Rc<RefCell<Option<Stats>>>,
    }

    /// Posts `query` and puts the answer, or what `failed` makes of an error, into
    /// `answers`.
    fn query<Q, A>(
        ctx: &Context,
        path: &'static str,
        query: Q,
        answers: Rc<RefCell<Vec<A>>>,
        failed: fn(Q, String) -> A,
    ) where
        Q: serde::Serialize + Clone + 'static,
        A: serde::de::DeserializeOwned + 'static,
    {
        let ctx = ctx.clone();
        wasm_bindgen_futures::spawn_local(async move {
            let body = serde_json::to_string(&query).expect("serializable");
            let query = query.clone();
            let answer = fetch_text(path, Some(body), true)
                .await
                .and_then(|t| serde_json::from_str(&t).map_err(|e| e.to_string()))
                .unwrap_or_else(|error| failed(query, error));
            answers.borrow_mut().push(answer);
            ctx.request_repaint();
        });
    }

    impl ServerBackend {
        fn request(
            &mut self,
            path: &'static str,
            body: Option<String>,
            post: bool,
            ctx: &Context,
        ) {
            self.sent += 1;
            let (number, inbox, ctx) = (self.sent, self.inbox.clone(), ctx.clone());
            wasm_bindgen_futures::spawn_local(async move {
                let outcome = fetch(path, body, post).await;
                // The page is going away: do not act on what the new server says.
                if RELOADING.get() {
                    return;
                }
                let mut inbox = inbox.borrow_mut();
                if path == "/state.json" || path == "/check" {
                    inbox.polling = false;
                }
                if number < inbox.answered {
                    return;
                }
                inbox.answered = number;
                let mut snapshot = match outcome {
                    Ok(snapshot) => snapshot,
                    // Keep showing what there was, with the problem on top.
                    Err(error) => Snapshot {
                        revision: 0,
                        error: Some(error),
                        ..inbox.latest.clone()
                    },
                };
                if let Some(mismatch) = MISMATCH.with_borrow(Clone::clone) {
                    snapshot.error.get_or_insert(mismatch);
                }
                if snapshot.revision != inbox.latest.revision
                    // A restarted server counts from the start again.
                    || snapshot.awaiting_restore != inbox.latest.awaiting_restore
                    || snapshot.error != inbox.latest.error
                {
                    inbox.latest = snapshot;
                    inbox.new = true;
                    ctx.request_repaint();
                }
            });
        }
    }

    impl Backend for ServerBackend {
        fn can_keep_spare(&self) -> bool {
            true
        }

        fn keep_spare(&mut self, ctx: &Context, keep: bool) {
            self.browser.follower.keep_spare(keep);
            // Acted on when polled.
            ctx.request_repaint();
        }

        fn reload(&mut self, ctx: &Context) {
            self.request("/reload", None, true, ctx);
        }

        fn reload_if_changed(&mut self, ctx: &Context) {
            if !std::mem::replace(&mut self.inbox.borrow_mut().polling, true) {
                self.request("/check", None, true, ctx);
            }
        }

        fn restore(&mut self, ctx: &Context, restore: Restore) {
            let body = serde_json::to_string(&restore).expect("serializable");
            self.request("/restore", Some(body), true, ctx);
        }

        fn set_parameter(&mut self, ctx: &Context, key: ParamKey, text: Option<String>) {
            let body = serde_json::to_string(&SetParameter { key, text }).expect("serializable");
            self.request("/parameter", Some(body), true, ctx);
        }

        fn request_page(&mut self, ctx: &Context, q: PageQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.page(q);
                // Sent on the next frame.
                ctx.request_repaint();
                return;
            }
            query(ctx, "/table", q, self.pages.clone(), |query, error| Page {
                query,
                rows: Err(error),
            });
        }

        fn request_image(&mut self, ctx: &Context, q: ImageQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.image(q);
                // Sent on the next frame.
                ctx.request_repaint();
                return;
            }
            query(ctx, "/image", q, self.images.clone(), |query, error| ImageData {
                query,
                content: Err(error),
            });
        }

        fn request_value(&mut self, ctx: &Context, q: ValueQuery) {
            if is_browser_run(q.run) {
                self.browser.follower.value(q);
                // Sent on the next frame.
                ctx.request_repaint();
                return;
            }
            query(ctx, "/value", q, self.values.clone(), |query, error| ValueData {
                query,
                page: Err(error),
            });
        }

        fn poll_values(&mut self, _: &Context) -> Vec<ValueData> {
            let mut values = std::mem::take(&mut *self.values.borrow_mut());
            values.extend(self.browser.follower.take_values());
            values
        }

        fn request_stats(&mut self, ctx: &Context) {
            let (stats, ctx) = (self.stats.clone(), ctx.clone());
            let memory = |worker: &Option<PyWorker>| {
                let worker = worker.as_ref().filter(|w| !w.failed.get())?;
                worker.memory.get()
            };
            let pyodide = memory(&self.browser.worker);
            let pyodide_spare = memory(&self.browser.spare);
            wasm_bindgen_futures::spawn_local(async move {
                // Failures show as the server's part being unknown.
                let server = fetch_text("/stats", None, false)
                    .await
                    .ok()
                    .and_then(|t| serde_json::from_str::<Stats>(&t).ok())
                    .unwrap_or_default();
                *stats.borrow_mut() = Some(Stats {
                    browser: Some(browser_memory()),
                    pyodide,
                    pyodide_spare,
                    ..server
                });
                ctx.request_repaint();
            });
        }

        fn poll_stats(&mut self, _: &Context) -> Option<Stats> {
            self.stats.borrow_mut().take()
        }

        fn set_theme(&mut self, ctx: &Context, dark: bool) {
            let body = serde_json::to_string(&SetTheme { dark }).expect("serializable");
            self.request("/theme", Some(body), true, ctx);
        }

        fn open_file(&mut self, ctx: &Context, file: String) {
            let body = serde_json::to_string(&OpenFile { file }).expect("serializable");
            self.request("/open", Some(body), true, ctx);
        }

        fn list_dir(&mut self, ctx: &Context, q: DirQuery) {
            query(ctx, "/files", q, self.listings.clone(), |query, error| Listing {
                query,
                entries: Err(error),
            });
        }

        fn poll_listings(&mut self, _: &Context) -> Vec<Listing> {
            std::mem::take(&mut *self.listings.borrow_mut())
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

        fn poll(&mut self, ctx: &Context) -> Option<Snapshot> {
            let now = ctx.input(|i| i.time);
            if now - self.last_poll >= POLL_INTERVAL
                && !std::mem::replace(&mut self.inbox.borrow_mut().polling, true)
            {
                self.last_poll = now;
                self.request("/state.json", None, false, ctx);
            }
            // Other tabs and computations change the state at any time.
            ctx.request_repaint_after(std::time::Duration::from_secs_f64(POLL_INTERVAL));
            {
                let mut inbox = self.inbox.borrow_mut();
                if std::mem::take(&mut inbox.new) {
                    self.browser.follower.follow(inbox.latest.clone(), now);
                }
            }
            self.browser.update(ctx);
            let follower = &mut self.browser.follower;
            follower.take_changed().then(|| follower.snapshot(now))
        }
    }

    /// Wraps the app to mirror what it shows into `data-*` attributes of the canvas,
    /// which a canvas does not expose otherwise, for the browser tests (only if the
    /// page's address asks for it, see [`wants_mirror`]):
    /// `data-nodes`, `data-error`, `data-watch`, `data-spare`, `data-upstream`,
    /// `data-downstream`,
    /// `data-dark`, the "Dark mode" button as `data-dark-pos`, the lines of the
    /// memory tooltip as `data-memory`,
    /// `data-reload-enabled`, the output
    /// table as `data-outputs` (JSON, node name to text), and the center of widgets
    /// (CSS pixels): the toolbar's as `data-reload-pos` / `data-settings-pos` (and,
    /// while the reload settings are open, `data-watch-pos` / `data-spare-pos`) /
    /// `data-upstream-pos` (`x,y`)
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
    /// (`updating`). The tabs are `data-tabs`, and the controls of plot settings
    /// `data-plot-settings` (JSON, text to `[x, y]`). For choosing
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
                    (t.node, serde_json::json!({"headers": headers, "rows": t.rows}))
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
                    (v.node, serde_json::json!({"rows": v.rows, "toggles": toggles}))
                })
                .collect();
            set("data-value-buttons", serde_json::to_string(&value_buttons).ok());
            set("data-values", serde_json::to_string(&values).ok());
            set("data-image-buttons", serde_json::to_string(&image_buttons).ok());
            set("data-images", serde_json::to_string(&images).ok());
            set("data-table-buttons", serde_json::to_string(&buttons).ok());
            set("data-tables", serde_json::to_string(&tables).ok());
            set("data-memory", Some(app.memory_lines().join("\n")));
            set("data-nodes", Some(app.snapshot().graph.nodes.len().to_string()));
            set("data-error", app.error().map(str::to_owned));
            set("data-watch", Some(app.watching().to_string()));
            let (upstream, downstream) = app.highlighting();
            set("data-upstream", Some(upstream.to_string()));
            set("data-dark", app.dark().map(|d| d.to_string()));
            set("data-dark-pos", Some(pos(bar.dark)));
            set("data-downstream", Some(downstream.to_string()));
            set("data-outputs", serde_json::to_string(&outputs).ok());
            set("data-inputs", serde_json::to_string(&inputs).ok());
            set("data-reload-pos", Some(pos(bar.reload)));
            let shown = |r: eframe::egui::Rect| (r != eframe::egui::Rect::ZERO).then(|| pos(r));
            set("data-settings-pos", Some(pos(bar.settings)));
            set("data-watch-pos", shown(bar.watch));
            set("data-spare-pos", shown(bar.spare));
            set("data-spare", Some(app.keeping_spare().to_string()));
            set("data-upstream-pos", Some(pos(bar.upstream)));
            set("data-reload-enabled", Some((!app.watching()).to_string()));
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
        let canvas = web_sys::window()
            .and_then(|w| w.document())
            .and_then(|d| d.get_element_by_id(&canvas_id))
            .ok_or_else(|| JsValue::from_str(&format!("no element with id `{canvas_id}`")))?
            .dyn_into::<HtmlCanvasElement>()?;

        let app = match state_json {
            Some(json) => {
                let entries = stored().await;
                let mut backend = ServerBackend::default();
                let snapshot = Snapshot::from_json(&json).unwrap_or_else(|e| Snapshot {
                    error: Some(format!("invalid state: {e}")),
                    ..Snapshot::default()
                });
                {
                    let mut inbox = backend.inbox.borrow_mut();
                    inbox.latest = snapshot.clone();
                    inbox.new = true;
                }
                backend.browser.follower.follow(snapshot.clone(), 0.0);
                let app = PlexureApp::from_snapshot(snapshot).with_backend(backend);
                match entries {
                    Some(entries) => app.with_store(entries, BrowserStore),
                    None => app,
                }
            }
            None => PlexureApp::default(),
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
