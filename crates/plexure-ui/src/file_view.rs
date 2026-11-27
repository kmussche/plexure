//! The file browser: a panel with the tree of directories and Python files below
//! the root, to choose the file to show. A directory is listed when it is opened.

use crate::spinner::spinner;
use crate::{PlexureApp, folder_dialog};
use egui::collapsing_header::CollapsingState;
use egui::{CollapsingHeader, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2};
use plexure_core::{DirQuery, Entry, Listing, format_bytes};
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
    /// The file whose session to end.
    shutdown: Option<String>,
}

/// The files with a Python session, with what is known of the memory it uses.
type Sessions = BTreeMap<String, Vec<String>>;

fn sessions(app: &PlexureApp) -> Sessions {
    let stats = app.status.stats.as_ref();
    app.snapshot
        .sessions
        .iter()
        .map(|session| {
            let memory = stats.and_then(|s| s.sessions.iter().find(|m| m.file == session.file));
            let mut lines = vec![format!(
                "Python session: {}",
                memory
                    .and_then(|m| m.python)
                    .map_or_else(|| "unknown".into(), format_bytes)
            )];
            if let Some(bytes) = memory.and_then(|m| m.pyodide) {
                lines.push(format!(
                    "Pyodide worker of this tab: {}",
                    format_bytes(bytes)
                ));
            }
            (session.file.clone(), lines)
        })
        .collect()
}

/// A power symbol (drawn, as egui's fonts have no such glyph), as a button ending
/// the session of `file`.
fn shutdown_button(ui: &mut Ui, file: &str, memory: &[String]) -> Response {
    let size = Vec2::splat(ui.spacing().interact_size.y);
    let (rect, response) = ui.allocate_exact_size(size, Sense::click());
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("shut down {file}"))
    });
    if ui.is_rect_visible(rect) {
        let visuals = ui.style().interact(&response);
        if response.hovered() {
            ui.painter()
                .rect_filled(rect, visuals.corner_radius, visuals.weak_bg_fill);
        }
        let stroke = Stroke::new(1.5, visuals.fg_stroke.color);
        let center = rect.center();
        let radius = size.y * 0.28;
        // A circle open at the top, and a line into the opening.
        let points = (0..=24)
            .map(|i| {
                let angle = (-55.0 + 290.0 * i as f32 / 24.0_f32).to_radians();
                center + radius * egui::vec2(angle.cos(), angle.sin())
            })
            .collect();
        ui.painter().add(Shape::line(points, stroke));
        let top = center - egui::vec2(0.0, radius * 1.35);
        ui.painter()
            .line_segment([top, center - egui::vec2(0.0, radius * 0.2)], stroke);
    }
    response.on_hover_ui(|ui| {
        ui.strong("Shut down the Python session");
        for line in memory {
            ui.label(line);
        }
    })
}

pub(crate) fn show(app: &mut PlexureApp, ui: &mut Ui) {
    let Some(root) = app.snapshot.root.clone() else {
        return;
    };
    let current = app.snapshot.file.clone();
    let can_change_root = app.snapshot.can_change_root;
    let mut change_root = false;
    let sessions = sessions(app);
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
        directory(browser, ui, "", current.as_deref(), &sessions, &mut actions);
        // Files outside the root cannot be chosen, but their sessions ended.
        let outside = sessions.iter().filter(|(file, _)| file.starts_with('/'));
        for (i, (file, memory)) in outside.enumerate() {
            if i == 0 {
                ui.separator();
                ui.weak("Running outside this folder");
            }
            ui.horizontal(|ui| {
                if shutdown_button(ui, file, memory).clicked() {
                    actions.shutdown = Some(file.clone());
                }
                let selected = current.as_deref() == Some(file);
                ui.add_enabled(false, egui::Button::selectable(selected, file));
            });
        }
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
    if let Some(file) = actions.shutdown
        && let Some(backend) = &mut app.backend
    {
        backend.shutdown(ui.ctx(), file);
        ui.ctx().request_repaint();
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
    sessions: &Sessions,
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
                .show(ui, |ui| {
                    directory(browser, ui, &child, current, sessions, actions);
                });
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
            let response = ui
                .horizontal(|ui| {
                    let response = ui.selectable_label(selected, &entry.name);
                    if let Some(memory) = sessions.get(&child) {
                        let right = egui::Layout::right_to_left(egui::Align::Center);
                        ui.with_layout(right, |ui| {
                            if shutdown_button(ui, &child, memory).clicked() {
                                actions.shutdown = Some(child.clone());
                            }
                        });
                    }
                    response
                })
                .inner;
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
