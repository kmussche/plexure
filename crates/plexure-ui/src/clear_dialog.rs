//! The window asking whether stored results really are to be removed.

use crate::PlexureApp;
use egui::Context;
use plexure_core::UiAction;

pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(id) = app.confirm_clear else {
        return;
    };
    let graph = &app.snapshot.graph;
    let Some(node) = graph.node(id) else {
        app.confirm_clear = None;
        return;
    };
    // Those with something to remove.
    let mut affected = graph.downstream_nodes(id);
    affected.insert(id);
    let storing: Vec<_> = affected
        .iter()
        .filter_map(|&n| graph.node(n))
        .filter(|n| n.storage.any())
        .collect();
    let names: Vec<&str> = storing.iter().map(|n| n.name.as_str()).collect();
    let mut question = format!(
        "Remove all stored results of {}? What is shown stays.",
        names.join(", ")
    );
    if storing.iter().any(|n| n.storage.persist) {
        question += " Those in the database are removed for all who share it";
        question += if storing
            .iter()
            .any(|n| n.storage.persist && n.stored_as.is_some())
        {
            ", with their files."
        } else {
            "."
        };
    }
    // Tables which no longer fit go as a whole.
    for n in &storing {
        if let Some(&rows) = app.snapshot.storing.resettable.get(&n.id) {
            question += &format!(
                "\n\nThe table of this version of {} no longer fits; clearing deletes its {} \
                 and makes a new one.",
                n.name,
                rows_text(rows)
            );
        }
    }
    let mut open = true;
    let mut answer = None;
    egui::Window::new(format!("Clear {}", node.name))
        .id(egui::Id::unique("clear-results"))
        .collapsible(false)
        .resizable(false)
        .default_width(360.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(180.0, 60.0))
        .open(&mut open)
        .show(ctx, |ui| {
            ui.label(question);
            ui.horizontal(|ui| {
                if ui.button("Clear results").clicked() {
                    answer = Some(true);
                }
                if ui.button("Cancel").clicked() {
                    answer = Some(false);
                }
            });
        });
    if answer == Some(true)
        && let Some(backend) = &mut app.backend
    {
        backend.send(ctx, UiAction::ClearResults { node: id });
    }
    if answer.is_some() || !open {
        app.confirm_clear = None;
        ctx.request_repaint();
    }
}

/// How many rows a table has, in words.
pub(crate) fn rows_text(rows: u64) -> String {
    match rows {
        1 => "1 row".to_owned(),
        rows => format!("{rows} rows"),
    }
}
