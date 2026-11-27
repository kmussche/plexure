//! The "Reload settings" window, opened with ⚙ in the toolbar.

use crate::PlexureApp;
use egui::{Context, Pos2, Rect};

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
    app.toolbar.watch = Rect::ZERO;
    app.toolbar.spare = Rect::ZERO;
    let Some(window) = &app.reload_settings else {
        return;
    };
    let connected = app.backend.is_some();
    // Only where there are browser workers to keep one of.
    let workers = app.backend.as_ref().is_some_and(|b| b.can_keep_spare());
    let mut open = true;
    egui::Window::new("Reload settings")
        .collapsible(false)
        .resizable(false)
        .default_pos(window.position)
        .open(&mut open)
        .show(ctx, |ui| {
            ui.set_max_width(300.0);
            let watch = egui::Checkbox::new(&mut app.watch, "Watch for changes");
            app.toolbar.watch = ui
                .add_enabled(connected, watch)
                .on_hover_text("Reload whenever the file changes")
                .rect;
            if workers {
                ui.separator();
                app.toolbar.spare = ui
                    .checkbox(&mut app.spare, "Keep a spare Pyodide worker")
                    .rect;
                ui.weak(
                    "Makes reloading nodes computed in the browser quick, for a few \
                     hundred MB more memory in each browser tab.",
                );
            }
        });
    if !open {
        app.reload_settings = None;
        ctx.request_repaint();
    }
}
