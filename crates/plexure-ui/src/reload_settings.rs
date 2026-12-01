//! The "Reload settings" window, opened with ⚙ in the toolbar.

use crate::{OnChange, PlexureApp};
use egui::{Context, Pos2, Rect};
use plexure_core::PyodideMode;

/// The window while it is open.
#[derive(Debug)]
pub(crate) struct ReloadSettings {
    /// Where it first appears: below its button.
    position: Pos2,
}

impl ReloadSettings {
    pub fn below(button: Rect) -> Self {
        Self {
            position: button.left_bottom(),
        }
    }
}

pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    app.toolbar.on_change = [Rect::ZERO; 3];
    app.toolbar.pyodide = [Rect::ZERO; 3];
    let Some(window) = &app.reload_settings else {
        return;
    };
    let connected = app.backend.is_some();
    // The session's to choose, unlike what a changed file does.
    let reachable = app.connected();
    // Only where browser nodes are computed in the browser.
    let browser = app
        .backend
        .as_ref()
        .is_some_and(|b| b.computes_in_browser())
        && !app.snapshot.computes_browser_nodes;
    let mut open = true;
    egui::Window::new("Reload settings")
        .collapsible(false)
        .resizable(false)
        .default_pos(window.position)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_max_width(300.0);
            ui.label("When the file changes");
            let choices = [
                (OnChange::Ignore, "Do nothing"),
                (OnChange::Highlight, "Highlight the Reload button"),
                (OnChange::Reload, "Reload automatically"),
            ];
            ui.add_enabled_ui(connected, |ui| {
                for (rect, (choice, text)) in app.toolbar.on_change.iter_mut().zip(choices) {
                    *rect = ui.radio_value(&mut app.on_change, choice, text).rect;
                }
            });
            if browser {
                ui.separator();
                ui.label("Browser nodes");
                let choices = [
                    (PyodideMode::Off, "Off: compute on the server"),
                    (PyodideMode::One, "One worker in the browser"),
                    (PyodideMode::Two, "Two workers: one spare"),
                ];
                ui.add_enabled_ui(reachable, |ui| {
                    for (rect, (mode, text)) in app.toolbar.pyodide.iter_mut().zip(choices) {
                        *rect = ui.radio_value(&mut app.pyodide_mode, mode, text).rect;
                    }
                });
                ui.weak(
                    "For all browser tabs. A spare makes reloading quick, for a few \
                     hundred MB more memory in each tab.",
                );
            }
        });
    if !open {
        app.reload_settings = None;
        ctx.request_repaint();
    }
}
