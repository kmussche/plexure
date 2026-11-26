//! The native egui app.

use crate::session::Session;
use crate::source::Source;
use eframe::egui::Context;
use plexure_core::{
    DirQuery, ImageData, ImageQuery, Listing, Page, PageQuery, ParamKey, Snapshot, ValueData,
    ValueQuery,
};
use plexure_ui::{Backend, PlexureApp};
use std::sync::mpsc::{Receiver, Sender, channel};

/// The UI's view of a local [`Session`].
struct LocalBackend {
    session: Session,
    /// Revision of the latest snapshot handed to the app.
    seen: u64,
    /// Answers to page requests arrive here, from the session's threads.
    pages: (Sender<Page>, Receiver<Page>),
    /// Likewise for image requests.
    images: (Sender<ImageData>, Receiver<ImageData>),
    /// Likewise for parts of structured results.
    values: (Sender<ValueData>, Receiver<ValueData>),
    /// Directory listings not yet handed to the app.
    listings: Vec<Listing>,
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
                .with_backend(LocalBackend {
                    session,
                    seen,
                    pages: channel(),
                    images: channel(),
                    listings: Vec::new(),
                    values: channel(),
                });
            Ok(Box::new(app))
        }),
    )
}
