//! The file browser: a window with the tree of directories and Python files below
//! the root, to choose the file to show. A directory is listed when it is opened.

use crate::PlexureApp;
use egui::{CollapsingHeader, Context, Rect, RichText, Ui};
use plexure_core::{DirQuery, Entry, Listing};
use std::collections::HashMap;

#[derive(Debug, Default)]
pub(crate) struct FileBrowser {
    pub open: bool,
    /// The directories asked for, by path; `None` while there is no answer.
    dirs: HashMap<String, Option<Result<Vec<Entry>, String>>>,
    /// Where the rows were drawn last frame.
    rows: Vec<(String, Rect)>,
}

impl FileBrowser {
    /// Opens or closes the window. Opening lists the directories anew.
    pub(crate) fn toggle(&mut self) {
        self.open = !self.open;
        if self.open {
            self.dirs.clear();
        }
    }

    pub(crate) fn receive(&mut self, listing: Listing) {
        // Not if it was asked for before refreshing.
        if let Some(dir) = self.dirs.get_mut(&listing.query.dir) {
            *dir = Some(listing.entries);
        }
    }

    pub(crate) fn rows(&self) -> &[(String, Rect)] {
        &self.rows
    }
}

/// What the user did in the window.
#[derive(Default)]
struct Actions {
    /// Directories to list.
    list: Vec<String>,
    /// The file to show.
    file: Option<String>,
}

pub(crate) fn show_window(app: &mut PlexureApp, ctx: &Context) {
    app.files.rows.clear();
    let Some(root) = app.snapshot.root.clone() else {
        return;
    };
    if !app.files.open {
        return;
    }
    let current = app.snapshot.file.clone();
    let browser = &mut app.files;
    let mut actions = Actions::default();
    let mut open = true;
    egui::Window::new("Files")
        .open(&mut open)
        .default_pos([16.0, 48.0])
        .default_size([300.0, 420.0])
        .show(ctx, |ui| {
            ui.horizontal(|ui| {
                if ui.button("Refresh").clicked() {
                    browser.dirs.clear();
                }
                ui.add(egui::Label::new(RichText::new(&root).weak()).truncate());
            });
            ui.separator();
            egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
                directory(browser, ui, "", current.as_deref(), &mut actions);
            });
        });
    browser.open = open;

    for dir in actions.list {
        if let Some(backend) = &mut app.backend {
            app.files.dirs.insert(dir.clone(), None);
            backend.list_dir(ctx, DirQuery { dir });
        }
    }
    if let Some(file) = actions.file
        && let Some(backend) = &mut app.backend
    {
        backend.open_file(ctx, file);
        app.files.open = false;
        ctx.request_repaint();
    }
}

/// The contents of the directory at `path` (empty for the root).
fn directory(
    browser: &mut FileBrowser,
    ui: &mut Ui,
    path: &str,
    current: Option<&str>,
    actions: &mut Actions,
) {
    let entries = match browser.dirs.get(path) {
        None => {
            actions.list.push(path.to_owned());
            ui.spinner();
            return;
        }
        Some(None) => {
            ui.spinner();
            return;
        }
        Some(Some(Err(error))) => {
            ui.colored_label(ui.visuals().error_fg_color, error);
            return;
        }
        Some(Some(Ok(entries))) => entries.clone(),
    };
    if entries.is_empty() {
        ui.weak("no Python files");
    }
    for entry in entries {
        let child = if path.is_empty() {
            entry.name.clone()
        } else {
            format!("{path}/{}", entry.name)
        };
        if entry.is_dir {
            let header = CollapsingHeader::new(format!("{}/", entry.name))
                .id_salt(("files", &child))
                // The way to the current file starts out open.
                .default_open(current.is_some_and(|c| c.starts_with(&format!("{child}/"))))
                .show(ui, |ui| directory(browser, ui, &child, current, actions));
            browser
                .rows
                .push((format!("{child}/"), header.header_response.rect));
        } else {
            let selected = current == Some(child.as_str());
            let response = ui.selectable_label(selected, &entry.name);
            response.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("open {child}"))
            });
            browser.rows.push((child.clone(), response.rect));
            if response.clicked() {
                actions.file = Some(child);
            }
        }
    }
}
