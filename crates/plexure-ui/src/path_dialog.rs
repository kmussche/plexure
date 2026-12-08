//! The window picking the value of a `pathlib.Path` parameter among the files and
//! directories where the node functions run.

use crate::spinner::spinner;
use crate::jobs_view::BaseOf;
use crate::tab_values::Dest;
use crate::{PlexureApp, pick_list};
use egui::{Context, Key};
use plexure_core::UiQuery;
use plexure_core::{Limits, ParamKey, PathListing, PathQuery, PathType};

/// What the path chosen is for.
#[derive(Clone, Debug)]
enum Goes {
    /// The value of a parameter: in the inputs or a tab.
    Parameter { dest: Dest, key: ParamKey },
    /// The base directory of an export, as the full path of the folder.
    ExportFolder(BaseOf),
}

#[derive(Debug)]
pub(crate) struct PathDialog {
    goes: Goes,
    /// The graph the parameter is of.
    graph_version: u64,
    label: String,
    limits: Limits,
    /// What the folder field says.
    field: String,
    /// What to list.
    wanted: PathQuery,
    /// What was last asked for.
    asked: Option<PathQuery>,
    found: Option<PathListing>,
    filter: String,
    /// Nothing was listed yet, so that a folder which is not there makes way for
    /// the one to start in.
    first: bool,
}

/// The folder to start in for the value `value`.
fn folder_of(value: &str) -> &str {
    match value.rfind('/') {
        Some(0) => "/",
        Some(end) => &value[..end],
        None => "",
    }
}

/// The value standing for the folder whose entries start with `prefix`.
fn folder_value(prefix: &str) -> String {
    match prefix {
        "" => ".".to_owned(),
        "/" => "/".to_owned(),
        _ => prefix.trim_end_matches('/').to_owned(),
    }
}

impl PathDialog {
    pub fn new(
        dest: Dest,
        key: ParamKey,
        graph_version: u64,
        label: String,
        limits: Limits,
        value: Option<&str>,
    ) -> Self {
        let dir = folder_of(value.unwrap_or_default()).to_owned();
        let goes = Goes::Parameter { dest, key };
        Self::starting(goes, graph_version, label, limits, dir)
    }

    /// Picks the base directory of the exports of `goes`, starting in `dir`.
    pub fn for_export_folder(graph_version: u64, dir: String, goes: BaseOf) -> Self {
        let limits = Limits {
            path_type: Some(PathType::Directory),
            ..Limits::default()
        };
        let goes = Goes::ExportFolder(goes);
        Self::starting(goes, graph_version, "the folder".to_owned(), limits, dir)
    }

    fn starting(
        goes: Goes,
        graph_version: u64,
        label: String,
        limits: Limits,
        dir: String,
    ) -> Self {
        Self {
            goes,
            graph_version,
            label,
            limits,
            field: dir.clone(),
            wanted: PathQuery { dir, hidden: false },
            asked: None,
            found: None,
            filter: String::new(),
            first: true,
        }
    }

    pub fn receive(&mut self, listing: PathListing) {
        // Not an answer overtaken by another question.
        if self.asked.as_ref() != Some(&listing.query) {
            return;
        }
        if listing.entries.is_err() && self.first && !listing.query.dir.is_empty() {
            self.first = false;
            self.go(String::new());
            return;
        }
        self.first = false;
        // As the folder is really called, unless something else is being typed.
        if listing.entries.is_ok() && self.field == listing.query.dir {
            self.field.clone_from(&listing.path);
            self.wanted.dir.clone_from(&listing.path);
            self.asked = Some(self.wanted.clone());
        }
        self.found = Some(listing);
    }

    fn go(&mut self, dir: String) {
        self.field.clone_from(&dir);
        self.wanted.dir = dir;
        self.found = None;
        self.filter.clear();
    }

    /// What can be picked, in words.
    fn accepts(&self) -> String {
        let what = match self.limits.path_type() {
            PathType::File => "A file",
            PathType::Directory => "A folder",
            PathType::Both => "A file or folder",
        };
        match self.limits.extensions.is_empty() {
            true => what.to_owned(),
            false => format!(
                "{what}; files ending in {}",
                self.limits.extensions.join(" or ")
            ),
        }
    }
}

pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(dialog) = &mut app.path_dialog else {
        return;
    };
    if dialog.graph_version != app.snapshot.graph_version {
        app.path_dialog = None;
        return;
    }
    if !app.offline && dialog.asked.as_ref() != Some(&dialog.wanted) {
        dialog.asked = Some(dialog.wanted.clone());
        let query = dialog.wanted.clone();
        if let Some(backend) = &mut app.backend {
            backend.ask(ctx, UiQuery::Paths(query));
        }
    }
    let mut open = true;
    let mut chosen: Option<String> = None;
    let offline = app.offline;
    egui::Window::new(format!("Pick {}", dialog.label))
        .id(egui::Id::unique("path dialog"))
        .collapsible(false)
        .default_width(420.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(210.0, 220.0))
        .open(&mut open)
        .show(ctx, |ui| {
            ui.weak(dialog.accepts());
            let edit = egui::TextEdit::singleline(&mut dialog.field)
                .hint_text("folder")
                .desired_width(f32::INFINITY);
            let field = ui.add(edit);
            field.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "path of the folder")
            });
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                dialog.go(dialog.field.clone());
                ui.ctx().request_repaint();
            }
            let found = dialog.found.clone();
            ui.horizontal(|ui| {
                let parent = found.as_ref().and_then(|f| f.parent.clone());
                let up = ui.add_enabled(parent.is_some(), egui::Button::new("⬆ Up"));
                if up.clicked()
                    && let Some(parent) = parent
                {
                    dialog.go(parent);
                    ui.ctx().request_repaint();
                }
                if ui
                    .checkbox(&mut dialog.wanted.hidden, "Hidden files")
                    .changed()
                {
                    dialog.found = None;
                    ui.ctx().request_repaint();
                }
                if dialog.limits.path_type() != PathType::File {
                    let usable = found.as_ref().filter(|f| f.entries.is_ok() && !offline);
                    let choose = egui::Button::new("Use this folder");
                    if ui.add_enabled(usable.is_some(), choose).clicked() {
                        chosen = usable.map(|f| match dialog.goes {
                            Goes::Parameter { .. } => folder_value(&f.prefix),
                            Goes::ExportFolder(_) => f.path.trim_end_matches('/').to_owned(),
                        });
                    }
                }
            });
            let edit = egui::TextEdit::singleline(&mut dialog.filter)
                .hint_text("Filter by name")
                .desired_width(f32::INFINITY);
            let filter = ui.add(edit);
            filter.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "filter by name")
            });
            let submitted = filter.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            ui.separator();
            let Some(found) = found else {
                if offline {
                    ui.weak("offline");
                } else {
                    spinner(ui);
                }
                return;
            };
            let entries = match &found.entries {
                Ok(entries) => entries,
                Err(error) => {
                    ui.colored_label(ui.visuals().error_fg_color, error);
                    return;
                }
            };
            // What can be picked, or leads to it.
            let kind = dialog.limits.path_type();
            let shown: Vec<_> = entries
                .iter()
                .filter(|e| {
                    e.is_dir
                        || (kind != PathType::Directory && dialog.limits.has_extension(&e.name))
                })
                .collect();
            let names: Vec<String> = shown
                .iter()
                .map(|e| match e.is_dir {
                    true => format!("{}/", e.name),
                    false => e.name.clone(),
                })
                .collect();
            let matches = pick_list::matching(&dialog.filter, &names);
            let mut clicked = None;
            if submitted && !dialog.filter.trim().is_empty() {
                clicked = matches.first().map(|&(i, _)| i);
            }
            egui::ScrollArea::vertical()
                .id_salt("paths")
                .max_height(240.0)
                .auto_shrink([false, true])
                .show(ui, |ui| {
                    if matches.is_empty() {
                        ui.weak("nothing to pick in here");
                    }
                    for (i, matched) in &matches {
                        let text = pick_list::marked(ui, &names[*i], matched);
                        let row = ui.add_enabled(!offline, egui::Button::selectable(false, text));
                        row.widget_info(|| {
                            let label = format!("pick {}", names[*i]);
                            egui::WidgetInfo::labeled(egui::Role::Button, !offline, label)
                        });
                        if row.clicked() {
                            clicked = Some(*i);
                        }
                    }
                    if found.incomplete {
                        ui.weak("Incomplete: there is too much in this folder to list all of it.");
                    }
                });
            if let Some(entry) = clicked.and_then(|i| shown.get(i)) {
                if entry.is_dir {
                    let dir = found.path.trim_end_matches('/');
                    dialog.go(format!("{dir}/{}", entry.name));
                    ui.ctx().request_repaint();
                } else {
                    chosen = Some(format!("{}{}", found.prefix, entry.name));
                }
            }
        });
    if let Some(value) = chosen {
        match dialog.goes.clone() {
            Goes::Parameter { dest, key } => {
                app.drafts.remove(&(dest.clone(), key));
                app.enter(ctx, &dest, key, Some(value));
            }
            Goes::ExportFolder(BaseOf::Job) => crate::jobs_view::base_chosen(app, &value),
            Goes::ExportFolder(BaseOf::Export) => {
                crate::export_dialog::base_chosen(app, &value);
            }
        }
        open = false;
    }
    if !open {
        app.path_dialog = None;
        ctx.request_repaint();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn values_stand_for_folders() {
        assert_eq!(folder_of("a/b/c.csv"), "a/b");
        assert_eq!(folder_of("c.csv"), "");
        assert_eq!(folder_of("/c.csv"), "/");
        assert_eq!(folder_value(""), ".");
        assert_eq!(folder_value("a/b/"), "a/b");
        assert_eq!(folder_value("/"), "/");
    }
}
