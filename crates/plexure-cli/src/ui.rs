//! The native egui app.

use crate::control;
use crate::session::Session;
use crate::source::Source;
use crate::state_db::{BackgroundStore, StateDb};
use eframe::egui::Context;
use plexure_core::command::SessionKind;
use plexure_core::{ActionRequest, LogCursor, Snapshot, UiAction, UiQuery, UiReply};
use plexure_ui::{Backend, LogUpdate, OnChange, PlexureApp, RunUpdate, WATCH_INTERVAL, Window};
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
    /// Replies arrive here, from the session's threads and from those of slow
    /// queries.
    replies: (Sender<UiReply>, Receiver<UiReply>),
    /// How much of the log the app was handed.
    logged: LogCursor,
    ran: LogCursor,
    /// Kept, as on X11 and Wayland what is copied is gone with it.
    clipboard: Option<arboard::Clipboard>,
    copied: Option<Result<(), String>>,
}

impl Backend for LocalBackend {
    fn watch(&mut self, _: &Context, on_change: OnChange) {
        let watched = self
            .watcher
            .as_ref()
            .map_or(OnChange::Ignore, |w| w.on_change);
        if watched != on_change {
            self.watcher = (on_change != OnChange::Ignore)
                .then(|| Watcher::start(self.session.clone(), on_change));
        }
    }

    fn send(&mut self, _: &Context, action: UiAction) {
        self.session.apply(ActionRequest {
            graph_version: self.graph_version,
            // The only UI of the session.
            client: 0,
            action,
        });
    }

    fn ask(&mut self, ctx: &Context, query: UiQuery) {
        let (replies, ctx) = (self.replies.0.clone(), ctx.clone());
        // Memory use is asked every second, and not worth a frame.
        let repaint = !matches!(query, UiQuery::Stats);
        let answer = move |reply| {
            let _ = replies.send(reply);
            if repaint {
                ctx.request_repaint();
            }
        };
        if query.slow() {
            let session = self.session.clone();
            // The user of the native app may see all there is.
            std::thread::spawn(move || session.query(query, false, answer));
        } else {
            self.session.query(query, false, answer);
        }
    }

    fn copy_table(&mut self, ctx: &Context, html: String, text: String) {
        let clipboard = match &mut self.clipboard {
            Some(clipboard) => Ok(clipboard),
            none => arboard::Clipboard::new().map(|c| none.insert(c)),
        };
        let done = clipboard.and_then(|c| c.set_html(html, Some(text)));
        self.copied = Some(done.map_err(|e| e.to_string()));
        ctx.request_repaint();
    }

    fn poll_copied(&mut self, _: &Context) -> Option<Result<(), String>> {
        self.copied.take()
    }

    fn poll_replies(&mut self, _: &Context) -> Vec<UiReply> {
        self.replies.1.try_iter().collect()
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

    fn poll(&mut self, _: &Context) -> Option<Snapshot> {
        if self.session.revision() == self.seen {
            return None;
        }
        let snapshot = self.session.snapshot_for(0);
        self.seen = snapshot.revision;
        self.graph_version = snapshot.graph_version;
        Some(snapshot)
    }
}

/// Opens the state database. Without one, Plexure works but forgets.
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
    if let Some(window) = state
        .as_ref()
        .and_then(|(_, entries)| Window::load(entries))
    {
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
        // The application id (window class, directory of what eframe keeps): code, not text.
        "plexure",
        options,
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            session.on_change(move || ctx.request_repaint());
            let snapshot = session.snapshot_for(0);
            let seen = snapshot.revision;
            let graph_version = snapshot.graph_version;
            let mut app = PlexureApp::from_snapshot(snapshot)
                .with_plugins(plexure_ext::ui_plugins())
                .with_backend(LocalBackend {
                    session,
                    watcher: None,
                    seen,
                    graph_version,
                    clipboard: None,
                    copied: None,
                    replies: channel(),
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
