//! What users write about their nodes, parameters and files, as Markdown: in the
//! tooltips of their names, and if long in full in a window.

use crate::PlexureApp;
use egui::{Context, Id, Response, Ui};
use egui_commonmark::{CommonMarkCache, CommonMarkViewer};
use plexure_core::doc::preview;

/// The window with all of a text.
#[derive(Debug)]
pub(crate) struct Window {
    title: String,
    text: String,
}

pub(crate) fn markdown(ui: &mut Ui, cache: &mut CommonMarkCache, text: &str) {
    CommonMarkViewer::new().show(ui, cache, text);
}

/// Gives `response` a tooltip with `text`, below `above` if given. Of a long one
/// it has the beginning and a button opening a window with `title` and all of it.
pub(crate) fn tooltip(
    app: &mut PlexureApp,
    response: &Response,
    title: &str,
    above: Option<&str>,
    text: &str,
) {
    // An open window is not to be covered by what led to it.
    if app.help.is_some() {
        return;
    }
    let cache = &mut app.docs.cache;
    let mut more = false;
    response.clone().on_hover_ui(|ui| {
        ui.set_max_width(420.0);
        // Names would be cut off where they are, but not here.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Wrap);
        if let Some(above) = above {
            ui.label(above);
            ui.separator();
        }
        let shortened = preview(text);
        markdown(ui, cache, shortened.unwrap_or(text));
        if shortened.is_some() {
            more = ui.button("Read more…").clicked();
        }
    });
    if more {
        app.help = Some(Window {
            title: title.to_owned(),
            text: text.to_owned(),
        });
        response.ctx.request_repaint();
    }
}

/// Draws the window, while one is open.
pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(window) = &app.help else {
        return;
    };
    let cache = &mut app.docs.cache;
    let mut open = true;
    let modal = egui::Modal::new(Id::unique("help")).show(ctx, |ui| {
        let screen = ui.ctx().content_rect().size();
        ui.set_width((screen.x - 80.0).min(680.0));
        ui.heading(&window.title);
        ui.separator();
        // As high as the text needs and the screen allows, right away.
        let height = (screen.y - 160.0).max(100.0);
        egui::ScrollArea::vertical()
            .id_salt(("help-text", &window.title))
            .max_height(height)
            .min_scrolled_height(height)
            .auto_shrink([false, true])
            .show(ui, |ui| markdown(ui, cache, &window.text));
        ui.separator();
        if ui.button("Close").clicked() {
            open = false;
        }
    });
    if !open || modal.should_close() {
        app.help = None;
        ctx.request_repaint();
    }
}
