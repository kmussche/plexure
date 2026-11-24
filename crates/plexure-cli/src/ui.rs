//! The native egui app.

use crate::source::{Fingerprint, Source};
use plexure_core::{Graph, LoadState};
use plexure_ui::{Loader, PlexureApp};
use std::sync::mpsc::{Receiver, channel};

/// Reloads the graph from a [`Source`] on a background thread, so a slow Python
/// import never blocks the UI.
struct SourceLoader {
    source: Source,
    /// Fingerprint of the source as of the latest load that was started.
    loaded: Fingerprint,
    pending: Option<Receiver<Result<Graph, String>>>,
    /// Outcome of the load that finished, until the app picks it up.
    done: Option<Result<Graph, String>>,
}

impl SourceLoader {
    fn start(&mut self, ctx: &eframe::egui::Context) {
        if self.pending.is_some() {
            return;
        }
        // Taken before loading, so changes made while loading trigger another load.
        self.loaded = self.source.fingerprint();
        let (tx, rx) = channel();
        let (source, ctx) = (self.source.clone(), ctx.clone());
        std::thread::spawn(move || {
            let _ = tx.send(source.load());
            ctx.request_repaint();
        });
        self.pending = Some(rx);
    }
}

impl Loader for SourceLoader {
    fn reload(&mut self, ctx: &eframe::egui::Context) {
        self.start(ctx);
    }

    fn reload_if_changed(&mut self, ctx: &eframe::egui::Context) {
        if self.pending.is_none() && self.source.fingerprint() != self.loaded {
            self.start(ctx);
        }
    }

    fn poll(&mut self) -> Option<Result<Graph, String>> {
        if let Some(rx) = &self.pending
            && let Ok(result) = rx.try_recv()
        {
            self.pending = None;
            self.done = Some(result);
        }
        self.done.take()
    }
}

/// Runs the native egui app, showing the graph from `source`. Failing to load it is
/// shown in the UI. With `watch`, starts out reloading whenever the source changes.
pub fn run(source: Source, watch: bool) -> eframe::Result {
    // The fingerprint is taken before loading, so no edit is missed.
    let loaded = source.fingerprint();
    let initial = source.load_state(LoadState {
        watch,
        ..LoadState::default()
    });
    let app = PlexureApp::from_state(initial).with_loader(SourceLoader {
        source,
        loaded,
        pending: None,
        done: None,
    });
    eframe::run_native(
        plexure_ui::APP_TITLE,
        eframe::NativeOptions::default(),
        Box::new(|_cc| Ok(Box::new(app))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use eframe::egui::Context;
    use std::time::{Duration, Instant};

    fn wait_for(loader: &mut SourceLoader) -> Result<Graph, String> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(result) = loader.poll() {
                return result;
            }
            assert!(Instant::now() < deadline, "no result in time");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn graph(names: &[&str]) -> Graph {
        let mut g = Graph::new();
        for name in names {
            g.add_node(*name, None, vec![], "int").unwrap();
        }
        g
    }

    #[test]
    fn loader_reloads_on_demand_and_only_changed_files_when_checking() {
        let dir = std::env::temp_dir().join(format!("plexure-ui-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("graph.json");
        std::fs::write(&path, graph(&["a"]).to_json()).unwrap();

        let source = Source::new(Some(path.clone()));
        let mut loader = SourceLoader {
            loaded: source.fingerprint(),
            source,
            pending: None,
            done: None,
        };
        let ctx = Context::default();

        // Unchanged: checking does nothing, reloading loads.
        loader.reload_if_changed(&ctx);
        assert!(loader.pending.is_none());
        loader.reload(&ctx);
        assert_eq!(wait_for(&mut loader), Ok(graph(&["a"])));

        // Changed: checking loads the new graph, once.
        std::fs::write(&path, graph(&["a", "b"]).to_json()).unwrap();
        loader.reload_if_changed(&ctx);
        assert_eq!(wait_for(&mut loader), Ok(graph(&["a", "b"])));
        loader.reload_if_changed(&ctx);
        assert!(loader.pending.is_none());

        // A file that cannot be loaded is an error, not a crash; fixing it recovers.
        std::fs::write(&path, "{").unwrap();
        loader.reload_if_changed(&ctx);
        assert!(
            wait_for(&mut loader)
                .unwrap_err()
                .contains("invalid graph JSON")
        );
        std::fs::write(&path, graph(&["c"]).to_json()).unwrap();
        loader.reload_if_changed(&ctx);
        assert_eq!(wait_for(&mut loader), Ok(graph(&["c"])));
        let _ = std::fs::remove_dir_all(dir);
    }
}
