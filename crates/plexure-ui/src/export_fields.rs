//! What the editors of exports share: the placeholders of a path as buttons
//! which put one in the field, and the whole path of the first file.

use crate::PlexureApp;
use egui::text::{CCursor, CCursorRange};
use egui::{Id, RichText, Ui};
use plexure_core::Graph;
use plexure_core::job::{Job, ResolvedJob, full_path};

/// What a placeholder of a path stands for, by its name: `node`, `index` or the
/// label of a parameter of the axes.
fn meaning(name: &str) -> String {
    match name {
        "node" => "The name of the node".to_owned(),
        "index" => "The number of the image of a batch".to_owned(),
        label => format!("The value of {label} in the combination"),
    }
}

/// The placeholders a path may have: `{node}`, `{index}` and one for each label.
pub(crate) fn placeholders(labels: &[String]) -> Vec<String> {
    ["node", "index"]
        .iter()
        .map(|n| (*n).to_owned())
        .chain(labels.iter().cloned())
        .collect()
}

/// A row of small buttons, one per placeholder, which insert it into `text` at
/// the cursor of the field with `field` as its id (at the end if the field has
/// not been used yet).
pub(crate) fn placeholder_buttons(ui: &mut Ui, field: Id, text: &mut String, labels: &[String]) {
    ui.horizontal_wrapped(|ui| {
        ui.weak("Insert:");
        for name in placeholders(labels) {
            let shown = format!("{{{name}}}");
            let button = ui.small_button(&shown);
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("insert {shown}"))
            });
            if button.on_hover_text(meaning(&name)).clicked() {
                insert(ui.ctx(), field, text, &shown);
            }
        }
    });
}

/// Puts `piece` into `text` at the cursor of the field `field` and the cursor
/// after it; the field gets the focus back.
fn insert(ctx: &egui::Context, field: Id, text: &mut String, piece: &str) {
    let mut state = egui::TextEdit::load_state(ctx, field).unwrap_or_default();
    let length = text.chars().count();
    let at = state
        .cursor
        .char_range()
        .map_or(length, |range| usize::from(range.primary.index).min(length));
    let byte = text.char_indices().nth(at).map_or(text.len(), |(b, _)| b);
    text.insert_str(byte, piece);
    let end = CCursor::new(at + piece.chars().count());
    state.cursor.set_char_range(Some(CCursorRange::one(end)));
    state.store(ctx, field);
    ctx.memory_mut(|m| m.request_focus(field));
}

/// The whole path of the first file of export `export` (of `job.exports`): the
/// base directory made as the session makes it, then the rendered pattern.
pub(crate) fn first_file(
    app: &PlexureApp,
    graph: &Graph,
    job: &Job,
    resolved: &ResolvedJob,
    export: usize,
) -> Option<String> {
    let found = resolved.exports.iter().find(|e| e.index == export)?;
    let relative = resolved.path(graph, found, 0).path(0);
    let root = app.snapshot.root.as_deref().unwrap_or_default();
    Some(full_path(root, job.base.as_deref(), &relative))
}

/// Says where the first file goes, with `problem` (why the pattern is refused)
/// next to it in the colour of errors.
pub(crate) fn preview(ui: &mut Ui, file: Option<&str>, problem: Option<&str>) {
    let color = ui.visuals().error_fg_color;
    ui.horizontal_wrapped(|ui| {
        if let Some(file) = file {
            ui.label(format!("First file: {file}"));
        }
        if let Some(problem) = problem {
            ui.label(RichText::new(problem).color(color));
        }
    });
}
