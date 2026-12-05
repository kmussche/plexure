//! The window choosing another root folder: one typed in or browsed to, or one
//! from the history.

use crate::PlexureApp;
use crate::spinner::spinner;
use egui::{Context, Key};
use plexure_core::{FolderQuery, Folders};
use plexure_core::{UiAction, UiQuery};

#[derive(Debug)]
pub(crate) struct FolderDialog {
    /// What the field says.
    path: String,
    /// What to list.
    wanted: String,
    /// What was last asked for.
    asked: Option<String>,
    found: Option<Folders>,
}

impl FolderDialog {
    /// Starts out in `root`.
    pub fn new(root: &str) -> Self {
        Self {
            path: root.to_owned(),
            wanted: root.to_owned(),
            asked: None,
            found: None,
        }
    }

    pub fn receive(&mut self, folders: Folders) {
        // Not an answer overtaken by another question.
        if self.asked.as_deref() == Some(&folders.query.path) {
            // As the directory is really called.
            if folders.entries.is_ok() && self.path == folders.query.path {
                self.path.clone_from(&folders.path);
                self.wanted.clone_from(&folders.path);
                self.asked = Some(folders.path.clone());
            }
            self.found = Some(folders);
        }
    }

    fn go(&mut self, path: String) {
        self.path.clone_from(&path);
        self.wanted = path;
        self.found = None;
    }
}

/// What the user chose.
enum Chosen {
    Root(String),
    /// Remove it from the history.
    Forget(String),
}

pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(dialog) = &mut app.folder_dialog else {
        return;
    };
    if !app.snapshot.can_change_root {
        app.folder_dialog = None;
        return;
    }
    if dialog.asked.as_ref() != Some(&dialog.wanted) {
        dialog.asked = Some(dialog.wanted.clone());
        let path = dialog.wanted.clone();
        if let Some(backend) = &mut app.backend {
            backend.ask(ctx, UiQuery::Folders(FolderQuery { path }));
        }
    }
    let current = app.snapshot.root.clone().unwrap_or_default();
    let recent: Vec<&String> = app.recent_roots.iter().filter(|r| **r != current).collect();
    let mut open = true;
    let mut chosen = None;
    egui::Window::new("Change root folder")
        .collapsible(false)
        .default_width(420.0)
        .default_pos(ctx.content_rect().center() - egui::vec2(210.0, 220.0))
        .open(&mut open)
        .show(ctx, |ui| {
            let edit = egui::TextEdit::singleline(&mut dialog.path)
                .hint_text("path of a folder")
                .desired_width(f32::INFINITY);
            let field = ui.add(edit);
            field.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "folder path")
            });
            if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                dialog.go(dialog.path.clone());
                ui.ctx().request_repaint();
            }
            let found = dialog.found.clone();
            // Only what is shown, not what is being typed.
            let usable = found
                .as_ref()
                .filter(|f| f.entries.is_ok() && dialog.path == f.path);
            ui.horizontal(|ui| {
                let parent = found.as_ref().and_then(|f| f.parent.clone());
                let up = ui.add_enabled(parent.is_some(), egui::Button::new("⬆ Up"));
                if up.clicked()
                    && let Some(parent) = parent
                {
                    dialog.go(parent);
                    ui.ctx().request_repaint();
                }
                let choose = egui::Button::new("Use this folder");
                if ui.add_enabled(usable.is_some(), choose).clicked() {
                    chosen = usable.map(|f| Chosen::Root(f.path.clone()));
                }
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt("folders")
                .max_height(240.0)
                .auto_shrink([false, true])
                .show(ui, |ui| match found.as_ref().map(|f| &f.entries) {
                    None => {
                        spinner(ui);
                    }
                    Some(Err(error)) => {
                        ui.colored_label(ui.visuals().error_fg_color, error);
                    }
                    Some(Ok(entries)) if entries.is_empty() => {
                        ui.weak("no folders in here");
                    }
                    Some(Ok(entries)) => {
                        for (name, path) in entries {
                            let row = ui.selectable_label(false, format!("{name}/"));
                            if row.clicked() {
                                dialog.go(path.clone());
                                ui.ctx().request_repaint();
                            }
                        }
                    }
                });
            if recent.is_empty() {
                return;
            }
            ui.separator();
            ui.strong("Recent");
            for &path in &recent {
                ui.horizontal(|ui| {
                    let remove = ui
                        .small_button("✖")
                        .on_hover_text("Remove from the history");
                    remove.widget_info(|| {
                        let label = format!("remove {path} from the history");
                        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                    });
                    if remove.clicked() {
                        chosen = Some(Chosen::Forget(path.clone()));
                    }
                    let row = ui.add(egui::Button::selectable(false, path).truncate());
                    if row.clicked() {
                        chosen = Some(Chosen::Root(path.clone()));
                    }
                });
            }
        });
    match chosen {
        Some(Chosen::Root(root)) => {
            if let Some(backend) = &mut app.backend {
                backend.send(ctx, UiAction::ChangeRoot { root });
            }
            open = false;
        }
        Some(Chosen::Forget(root)) => {
            app.recent_roots.retain(|r| *r != root);
            ctx.request_repaint();
        }
        None => {}
    }
    if !open {
        app.folder_dialog = None;
        ctx.request_repaint();
    }
}
