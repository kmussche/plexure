//! The file browser: a panel with the tree of directories and Python files below
//! the root, to choose the file to show. A directory is listed when it is opened.

use crate::spinner::spinner;
use crate::{PlexureApp, folder_dialog};
use egui::collapsing_header::CollapsingState;
use egui::{CollapsingHeader, Rect, RichText, Ui};
use plexure_core::{DirQuery, Entry, Listing};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Default)]
pub(crate) struct FileBrowser {
    pub open: bool,
    /// Which directories were opened or closed.
    pub dirs_open: BTreeMap<String, bool>,
    /// The directories asked for, by path; `None` while there is no answer.
    dirs: HashMap<String, Option<Result<Vec<Entry>, String>>>,
    /// Where the rows were drawn last frame.
    rows: Vec<(String, Rect)>,
}

impl FileBrowser {
    /// Shows or hides it. Showing lists the directories anew.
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

    /// Forgets what was listed, for another root with these directories opened or
    /// closed.
    pub(crate) fn reset(&mut self, dirs_open: BTreeMap<String, bool>) {
        self.dirs.clear();
        self.dirs_open = dirs_open;
    }

    pub(crate) fn rows(&self) -> &[(String, Rect)] {
        &self.rows
    }

    /// Before drawing a frame, in which it may not be drawn.
    pub(crate) fn forget_rows(&mut self) {
        self.rows.clear();
    }
}

/// What the user did in the browser.
#[derive(Default)]
struct Actions {
    /// Directories to list.
    list: Vec<String>,
    /// The file to show.
    file: Option<String>,
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let Some(root) = app.snapshot.root.clone() else {
        return;
    };
    let current = app.snapshot.file.clone();
    let can_change_root = app.snapshot.can_change_root;
    let mut change_root = false;
    let browser = &mut app.files;
    let mut actions = Actions::default();
    ui.horizontal(|ui| {
        let refresh = ui.button("🔃 Refresh");
        refresh.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "Refresh")
        });
        if refresh.clicked() {
            browser.dirs.clear();
        }
        if can_change_root {
            let change = ui.button("📂").on_hover_text("Change the root folder");
            change.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Change root folder")
            });
            change_root = change.clicked();
        }
        ui.add(egui::Label::new(RichText::new(&root).weak()).truncate());
    });
    ui.separator();
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        directory(browser, ui, "", current.as_deref(), &mut actions);
    });

    if change_root {
        app.folder_dialog = Some(folder_dialog::FolderDialog::new(&root));
        ui.ctx().request_repaint();
    }
    for dir in actions.list {
        if let Some(backend) = &mut app.backend {
            app.files.dirs.insert(dir.clone(), None);
            backend.list_dir(ui.ctx(), DirQuery { dir });
        }
    }
    if let Some(file) = actions.file
        && let Some(backend) = &mut app.backend
    {
        backend.open_file(ui.ctx(), file);
        ui.ctx().request_repaint();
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
            spinner(ui);
            return;
        }
        Some(None) => {
            spinner(ui);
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
            // The way to the current file starts out open.
            let default_open = browser
                .dirs_open
                .get(&child)
                .copied()
                .unwrap_or_else(|| current.is_some_and(|c| c.starts_with(&format!("{child}/"))));
            let header = CollapsingHeader::new(format!("{}/", entry.name))
                .id_salt(("files", &child))
                .default_open(default_open)
                .show(ui, |ui| directory(browser, ui, &child, current, actions));
            if header.header_response.clicked()
                && let Some(state) = CollapsingState::load(ui.ctx(), header.header_response.id)
            {
                browser.dirs_open.insert(child.clone(), state.is_open());
            }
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
