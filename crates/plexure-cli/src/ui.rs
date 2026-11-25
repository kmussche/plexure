//! The native egui app.

use crate::session::Session;
use crate::source::Source;
use eframe::egui::Context;
use plexure_core::{ParamKey, Snapshot};
use plexure_ui::{Backend, PlexureApp};

/// The UI's view of a local [`Session`].
struct LocalBackend {
    session: Session,
    /// Revision of the latest snapshot handed to the app.
    seen: u64,
}

impl Backend for LocalBackend {
    fn reload(&mut self, _: &Context) {
        self.session.reload();
    }

    fn reload_if_changed(&mut self, _: &Context) {
        self.session.reload_if_changed();
    }

    fn set_parameter(&mut self, _: &Context, key: ParamKey, text: Option<String>) {
        self.session.set_parameter(key, text);
    }

    fn poll(&mut self, _: &Context) -> Option<Snapshot> {
        if self.session.revision() == self.seen {
            return None;
        }
        let snapshot = self.session.snapshot();
        self.seen = snapshot.revision;
        Some(snapshot)
    }
}

/// Runs the native egui app, computing the graph from `source`. Failing to load it is
/// shown in the UI. With `watch`, starts out reloading whenever the file changes.
pub fn run(source: Source, watch: bool) -> eframe::Result {
    let session = Session::new(source, watch);
    eframe::run_native(
        plexure_ui::APP_TITLE,
        eframe::NativeOptions::default(),
        Box::new(move |cc| {
            let ctx = cc.egui_ctx.clone();
            session.on_change(move || ctx.request_repaint());
            let snapshot = session.snapshot();
            let seen = snapshot.revision;
            let app = PlexureApp::from_snapshot(snapshot)
                .with_backend(LocalBackend { session, seen });
            Ok(Box::new(app))
        }),
    )
}
