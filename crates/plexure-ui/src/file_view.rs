//! The file browser: a window with the tree of directories and Python files below
//! the root, to choose the file to show. A directory is listed when it is opened.

use crate::PlexureApp;
use crate::persist::Frame;
use egui::collapsing_header::CollapsingState;
use egui::{CollapsingHeader, Context, Rect, RichText, Ui};
use plexure_core::{DirQuery, Entry, Listing};
use std::collections::{BTreeMap, HashMap};

#[derive(Debug, Default)]
pub(crate) struct FileBrowser {
    pub open: bool,
    /// Which directories were opened or closed.
    pub dirs_open: BTreeMap<String, bool>,
    /// Of the window.
    pub frame: Option<Frame>,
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
    let window = egui::Window::new("Files").open(&mut open);
    let window = Frame::place(browser.frame, window, [16.0, 48.0], [300.0, 420.0]);
    let shown = window.show(ctx, |ui| {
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
    if let Some(shown) = shown {
        Frame::note(&mut browser.frame, &shown);
    }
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
