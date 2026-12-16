//! The window with the report of diagnostics ([`UiQuery::Diagnose`]), opened from
//! the Runs panel: for when something does not finish.

use crate::{PlexureApp, icons};
use egui::{Context, RichText, Ui};
use plexure_core::UiQuery;

/// The report asked for, while its window is open.
#[derive(Default)]
pub(crate) struct Diagnosis {
    /// `None` until it is answered.
    report: Option<String>,
}

/// The button which asks for a report.
pub(crate) fn button(app: &mut PlexureApp, ui: &mut Ui) {
    let button = ui.small_button(icons::DIAGNOSE);
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "Diagnose"));
    let button = button.on_hover_text(
        "Diagnose: what Plexure and the Python worker are doing, to see why a node does not finish",
    );
    if button.clicked() {
        ask(app, ui.ctx());
    }
}

fn ask(app: &mut PlexureApp, ctx: &Context) {
    app.diagnosis = Some(Diagnosis::default());
    if let Some(backend) = &mut app.backend {
        backend.ask(ctx, UiQuery::Diagnose);
    }
    ctx.request_repaint();
}

impl Diagnosis {
    pub(crate) fn receive(&mut self, report: String) {
        self.report = Some(report);
    }
}

pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(diagnosis) = &app.diagnosis else {
        return;
    };
    let mut open = true;
    let mut again = false;
    egui::Window::new("Diagnostics")
        .open(&mut open)
        .collapsible(false)
        .default_size([640.0, 420.0])
        .show(ctx, |ui| {
            let Some(report) = &diagnosis.report else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label("asking…");
                });
                return;
            };
            ui.horizontal(|ui| {
                if ui.button("Copy report").clicked() {
                    ui.ctx().copy_text(report.clone());
                }
                again = ui.button("Ask again").clicked();
            });
            egui::ScrollArea::both().show(ui, |ui| {
                ui.add(egui::Label::new(RichText::new(report).monospace()).extend());
            });
        });
    if again {
        ask(app, ctx);
    } else if !open {
        app.diagnosis = None;
    }
}
