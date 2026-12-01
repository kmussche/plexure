//! The native egui app.

use crate::control;
use crate::session::Session;
use crate::source::Source;
use eframe::egui::Context;
use plexure_core::command::SessionKind;
use plexure_core::{
    AnnotateRequest, Edit,
    DirQuery, DocQuery, FileDoc, FolderQuery, PathListing, PathQuery, Folders, FrameData, ImageData, ImageQuery, InteractQuery, Listing, LogCursor, Search, SearchQuery, Demand, NodeAction, NodeId,
    Page, PageQuery, ParamKey, Snapshot,
    ValueData, PipelineData, PipelineList, PipelineListQuery, PipelineQuery, TapData, TapQuery, Restore, RowQuery, SelectRow, Stats, TableRef, Unselect, ValueQuery,
};
use crate::state_db::{BackgroundStore, StateDb};
use plexure_ui::{
    Backend, LogUpdate, OnChange, PlexureApp, RunUpdate, WATCH_INTERVAL, Window,
};
use std::collections::BTreeSet;
use std::collections::BTreeMap;
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// Looks for changes of the file on a thread of its own, until dropped.
struct Watcher {
    on_change: OnChange,
    _stop: Sender<()>,
}

impl Watcher {
    fn start(session: Session, on_change: OnChange) -> Self {
        let (stop, stopped) = channel::<()>();
        std::thread::spawn(move || {
            let interval = Duration::from_secs_f64(WATCH_INTERVAL);
            loop {
                if on_change == OnChange::Reload {
                    session.reload_if_changed();
                } else {
                    session.check_changes();
                }
                if stopped.recv_timeout(interval) != Err(RecvTimeoutError::Timeout) {
                    break;
                }
            }
        });
        Self {
            on_change,
            _stop: stop,
        }
    }
}

/// The UI's view of a local [`Session`].
struct LocalBackend {
    session: Session,
    watcher: Option<Watcher>,
    /// Revision of the latest snapshot handed to the app.
    seen: u64,
    /// Of the graph in it.
    graph_version: u64,
    /// Answers to page requests arrive here, from the session's threads.
    pages: (Sender<Page>, Receiver<Page>),
    /// Likewise for image requests.
    images: (Sender<ImageData>, Receiver<ImageData>),
    /// And for the frames of interactive plots.
    frames: (Sender<FrameData>, Receiver<FrameData>),
    /// Likewise for parts of structured results.
    values: (Sender<ValueData>, Receiver<ValueData>),
    pipelines: (Sender<PipelineData>, Receiver<PipelineData>),
    pipeline_lists: (Sender<PipelineList>, Receiver<PipelineList>),
    taps: (Sender<TapData>, Receiver<TapData>),
    /// Directory listings not yet handed to the app.
    listings: Vec<Listing>,
    file_docs: Vec<FileDoc>,
    /// Searches for files arrive here, from threads of their own.
    searches: (Sender<Search>, Receiver<Search>),
    /// Likewise for directories to choose a root from.
    folders: Vec<Folders>,
    paths: Vec<PathListing>,
    /// Memory use not yet handed to the app.
    stats: Option<Stats>,
    /// How much of the log the app was handed.
    logged: LogCursor,
    ran: LogCursor,
}

impl Backend for LocalBackend {
    fn reload(&mut self, _: &Context) {
        self.session.reload();
    }

    fn watch(&mut self, _: &Context, on_change: OnChange) {
        let watched = self.watcher.as_ref().map_or(OnChange::Ignore, |w| w.on_change);
        if watched != on_change {
            self.watcher = (on_change != OnChange::Ignore)
                .then(|| Watcher::start(self.session.clone(), on_change));
        }
    }

    fn restore(&mut self, _: &Context, restore: Restore) {
        self.session.restore(restore);
    }

    fn set_parameter(&mut self, _: &Context, key: ParamKey, text: Option<String>) {
        self.session.set_parameter(key, text);
    }

    fn forget_recent(&mut self, _: &Context, key: ParamKey, value: String) {
        self.session.forget_recent(key, &value);
    }

    fn browse_paths(&mut self, ctx: &Context, query: PathQuery) {
        // The user of the native app may see all there is.
        self.paths.push(self.session.browse(query, false));
        ctx.request_repaint();
    }

    fn poll_paths(&mut self, _: &Context) -> Vec<PathListing> {
        std::mem::take(&mut self.paths)
    }

    fn reset_parameters(&mut self, _: &Context) {
        self.session.reset_parameters();
    }

    fn select_row(&mut self, _: &Context, row: RowQuery) {
        self.session.select(SelectRow {
            graph_version: self.graph_version,
            row,
        });
    }

    fn unselect(&mut self, _: &Context, table: TableRef) {
        self.session.unselect(Unselect {
            graph_version: self.graph_version,
            table,
        });
    }

    fn annotate(&mut self, _: &Context, edit: Edit) {
        self.session.annotate(AnnotateRequest {
            graph_version: self.graph_version,
            edit,
        });
    }

    fn recompute(&mut self, _: &Context, node: NodeId) {
        let graph_version = self.graph_version;
        self.session.recompute(NodeAction {
            graph_version,
            node,
        });
    }

    fn cancel(&mut self, _: &Context, run: u64) {
        self.session.cancel(run);
    }

    fn demand(&mut self, _: &Context, graph_version: u64, nodes: &BTreeSet<String>) {
        self.session.demand(Demand {
            // The only UI of the session.
            client: 0,
            graph_version,
            nodes: nodes.clone(),
        });
    }

    fn confirm(&mut self, _: &Context, run: u64) {
        self.session.confirm(run);
    }

    fn resume(&mut self, _: &Context, node: NodeId) {
        let graph_version = self.graph_version;
        self.session.resume(NodeAction {
            graph_version,
            node,
        });
    }

    fn clear_results(&mut self, _: &Context, node: NodeId) {
        let graph_version = self.graph_version;
        self.session.clear_results(NodeAction {
            graph_version,
            node,
        });
    }

    fn request_page(&mut self, ctx: &Context, query: PageQuery) {
        let (pages, ctx) = (self.pages.0.clone(), ctx.clone());
        self.session.page(query, move |page| {
            let _ = pages.send(page);
            ctx.request_repaint();
        });
    }

    fn poll_pages(&mut self, _: &Context) -> Vec<Page> {
        self.pages.1.try_iter().collect()
    }

    fn request_frame(&mut self, ctx: &Context, query: InteractQuery) {
        let (frames, ctx) = (self.frames.0.clone(), ctx.clone());
        self.session.interact(query, move |frame| {
            let _ = frames.send(frame);
            ctx.request_repaint();
        });
    }

    fn poll_frames(&mut self, _: &Context) -> Vec<FrameData> {
        self.frames.1.try_iter().collect()
    }

    fn request_image(&mut self, ctx: &Context, query: ImageQuery) {
        let (images, ctx) = (self.images.0.clone(), ctx.clone());
        self.session.image(query, move |image| {
            let _ = images.send(image);
            ctx.request_repaint();
        });
    }

    fn poll_images(&mut self, _: &Context) -> Vec<ImageData> {
        self.images.1.try_iter().collect()
    }

    fn request_value(&mut self, ctx: &Context, query: ValueQuery) {
        let (values, ctx) = (self.values.0.clone(), ctx.clone());
        self.session.value(query, move |value| {
            let _ = values.send(value);
            ctx.request_repaint();
        });
    }

    fn poll_values(&mut self, _: &Context) -> Vec<ValueData> {
        self.values.1.try_iter().collect()
    }

    fn request_pipeline(&mut self, ctx: &Context, query: PipelineQuery) {
        let (pipelines, ctx) = (self.pipelines.0.clone(), ctx.clone());
        self.session.pipeline(query, move |pipeline| {
            let _ = pipelines.send(pipeline);
            ctx.request_repaint();
        });
    }

    fn poll_pipelines(&mut self, _: &Context) -> Vec<PipelineData> {
        self.pipelines.1.try_iter().collect()
    }

    fn request_pipeline_list(&mut self, ctx: &Context, query: PipelineListQuery) {
        let (lists, ctx) = (self.pipeline_lists.0.clone(), ctx.clone());
        self.session.pipelines(query, move |list| {
            let _ = lists.send(list);
            ctx.request_repaint();
        });
    }

    fn poll_pipeline_lists(&mut self, _: &Context) -> Vec<PipelineList> {
        self.pipeline_lists.1.try_iter().collect()
    }

    fn request_tap(&mut self, ctx: &Context, query: TapQuery) {
        let (taps, ctx) = (self.taps.0.clone(), ctx.clone());
        self.session.tap(query, move |tap| {
            let _ = taps.send(tap);
            ctx.request_repaint();
        });
    }

    fn poll_taps(&mut self, _: &Context) -> Vec<TapData> {
        self.taps.1.try_iter().collect()
    }

    fn request_stats(&mut self, _: &Context) {
        self.stats = Some(self.session.stats());
    }

    fn poll_stats(&mut self, _: &Context) -> Option<Stats> {
        self.stats.take()
    }

    fn set_theme(&mut self, _: &Context, dark: bool) {
        self.session.set_theme(dark);
    }

    fn open_file(&mut self, _: &Context, file: String) {
        self.session.open(&file);
    }

    fn list_dir(&mut self, ctx: &Context, query: DirQuery) {
        self.listings.push(self.session.list_dir(query));
        ctx.request_repaint();
    }

    fn poll_listings(&mut self, _: &Context) -> Vec<Listing> {
        std::mem::take(&mut self.listings)
    }

    fn request_file_doc(&mut self, ctx: &Context, query: DocQuery) {
        self.file_docs.push(self.session.file_doc(query));
        ctx.request_repaint();
    }

    fn poll_file_docs(&mut self, _: &Context) -> Vec<FileDoc> {
        std::mem::take(&mut self.file_docs)
    }

    fn search_files(&mut self, ctx: &Context, query: SearchQuery) {
        let (session, found, ctx) = (self.session.clone(), self.searches.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = found.send(session.search(query));
            ctx.request_repaint();
        });
    }

    fn poll_searches(&mut self, _: &Context) -> Vec<Search> {
        self.searches.1.try_iter().collect()
    }

    fn list_folders(&mut self, ctx: &Context, query: FolderQuery) {
        self.folders.push(self.session.folders(query));
        ctx.request_repaint();
    }

    fn poll_folders(&mut self, _: &Context) -> Vec<Folders> {
        std::mem::take(&mut self.folders)
    }

    fn change_root(&mut self, _: &Context, root: String) {
        if let Err(error) = self.session.set_root(&root) {
            eprintln!("error: {error}");
        }
    }

    fn shutdown(&mut self, _: &Context, file: String) {
        self.session.shutdown(&file);
    }

    fn poll_logs(&mut self, _: &Context) -> Vec<LogUpdate> {
        let mut batch = self.session.logs(self.logged.after);
        // Another log is read from its start.
        if self.logged.after(batch.source) != self.logged.after {
            batch = self.session.logs(0);
        }
        if self.logged.take(&batch) {
            vec![LogUpdate::Server(batch)]
        } else {
            Vec::new()
        }
    }

    fn clear_logs(&mut self, _: &Context) {
        self.session.clear_logs();
    }

    fn poll_runs(&mut self, _: &Context) -> Vec<RunUpdate> {
        let mut batch = self.session.runs(self.ran.after);
        // Other runs are read from their start.
        if self.ran.after(batch.source) != self.ran.after {
            batch = self.session.runs(0);
        }
        if self.ran.take(&batch) {
            vec![RunUpdate::Server(batch)]
        } else {
            Vec::new()
        }
    }

    fn clear_runs(&mut self, _: &Context) {
        self.session.clear_runs();
    }

    fn poll(&mut self, _: &Context) -> Option<Snapshot> {
        if self.session.revision() == self.seen {
            return None;
        }
        let snapshot = self.session.snapshot();
        self.seen = snapshot.revision;
        self.graph_version = snapshot.graph_version;
        Some(snapshot)
    }
}

/// Opens the state database. Without one, plexure works but forgets.
fn open_state() -> Option<(StateDb, BTreeMap<String, String>)> {
    let Some(path) = StateDb::default_path() else {
        eprintln!("warning: no home directory, so nothing is kept after closing");
        return None;
    };
    match StateDb::open(&path).and_then(|db| db.load().map(|entries| (db, entries))) {
        Ok(opened) => Some(opened),
        Err(e) => {
            eprintln!(
                "warning: cannot use {}, so nothing is kept after closing: {e}",
                path.display()
            );
            None
        }
    }
}

/// Runs the native egui app, computing the graph from `source`. Failing to load it is
/// shown in the UI. How things were left is restored from the state database.
pub fn run(source: Source) -> eframe::Result {
    let state = open_state();
    let mut options = eframe::NativeOptions::default();
    if let Some(window) = state.as_ref().and_then(|(_, entries)| Window::load(entries)) {
        let mut viewport = options.viewport.with_inner_size(window.size);
        // Not everything (Wayland) lets a program place its window.
        if let Some(position) = window.position {
            viewport = viewport.with_position(position);
        }
        options.viewport = viewport.with_maximized(window.maximized);
    }
    let session = Session::awaiting_restore(source);
    let closing = session.clone();
    close_on_interrupt(session.clone());
    let commands = control::attach(session.clone(), SessionKind::Ui, None);
    // The app keeps it up to date; this is what the window opens with.
    options.viewport = options
        .viewport
        .with_title(plexure_ui::window_title(&session.snapshot()));
    eframe::run_native(
        plexure_ui::APP_TITLE,
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            session.on_change(move || ctx.request_repaint());
            let snapshot = session.snapshot();
            let seen = snapshot.revision;
            let graph_version = snapshot.graph_version;
            let mut app = PlexureApp::from_snapshot(snapshot).with_backend(LocalBackend {
                session,
                watcher: None,
                seen,
                graph_version,
                pages: channel(),
                images: channel(),
                frames: channel(),
                listings: Vec::new(),
                file_docs: Vec::new(),
                folders: Vec::new(),
                paths: Vec::new(),
                stats: None,
                values: channel(),
                pipelines: channel(),
                pipeline_lists: channel(),
                taps: channel(),
                searches: channel(),
                logged: LogCursor::default(),
                ran: LogCursor::default(),
            });
            if let Some((db, entries)) = state {
                app = app.with_store(entries, BackgroundStore::new(db));
            }
            Ok(Box::new(app))
        }),
    )?;
    drop(commands);
    // Gives nodes which can be told to stop the time to.
    closing.close();
    Ok(())
}

/// On Ctrl-C, gives nodes which can be told to stop the time to before exiting;
/// again exits at once.
fn close_on_interrupt(session: Session) {
    std::thread::spawn(move || {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build();
        let Ok(runtime) = runtime else {
            return;
        };
        runtime.block_on(async move {
            if tokio::signal::ctrl_c().await.is_err() {
                return;
            }
            let closed = tokio::task::spawn_blocking(move || session.close());
            tokio::select! {
                _ = closed => {}
                _ = tokio::signal::ctrl_c() => {}
            }
            std::process::exit(130);
        });
    });
}
