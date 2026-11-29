//! The file browser: a panel to choose the file to show, either from the tree of
//! directories and Python files below the root (a directory is listed when it is
//! opened) or from the list of the files there which define nodes.

use crate::spinner::spinner;
use crate::{PlexureApp, folder_dialog};
use egui::collapsing_header::CollapsingState;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    CollapsingHeader, Color32, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2, WidgetText,
};
use plexure_core::{DirQuery, Entry, Found, Listing, Modules, ModulesQuery, format_bytes};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Default)]
pub(crate) struct FileBrowser {
    pub open: bool,
    /// Whether it shows the files with nodes rather than the tree.
    pub modules: bool,
    /// The files with nodes, if asked for; `None` inside while there is no answer.
    found: Option<Option<Result<Found, String>>>,
    /// The number of the latest query for them.
    request: u64,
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
            self.refresh();
        }
    }

    /// Forgets what was listed and found, to ask anew.
    fn refresh(&mut self) {
        self.dirs.clear();
        self.found = None;
    }

    pub(crate) fn receive_modules(&mut self, modules: Modules) {
        // Not if it was asked for before refreshing.
        if modules.query.request == self.request
            && let Some(found) = &mut self.found
        {
            *found = Some(modules.found);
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
        self.refresh();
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
    /// To search for files with nodes.
    search: Option<ModulesQuery>,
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
            browser.refresh();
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
    ui.horizontal(|ui| {
        if ui.selectable_label(!browser.modules, "Files").clicked() {
            browser.modules = false;
        }
        let modules = ui
            .selectable_label(browser.modules, "Modules")
            .on_hover_text("The Python files which define plexure nodes");
        if modules.clicked() && !browser.modules {
            browser.modules = true;
            // Files may have changed since the last time.
            browser.found = None;
        }
    });
    ui.separator();
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        if browser.modules {
            module_list(browser, ui, current.as_deref(), &sessions, &mut actions);
        } else {
            directory(browser, ui, "", current.as_deref(), &sessions, &mut actions);
        }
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
    if let Some(query) = actions.search
        && let Some(backend) = &mut app.backend
    {
        app.files.found = Some(None);
        backend.list_modules(ui.ctx(), query);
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
            let name = entry.name.into();
            file_row(browser, ui, child, name, current, sessions, actions);
        }
    }
}

/// The files with nodes, by name, with the directories they are in.
fn module_list(
    browser: &mut FileBrowser,
    ui: &mut Ui,
    current: Option<&str>,
    sessions: &Sessions,
    actions: &mut Actions,
) {
    let found = match &browser.found {
        None => {
            browser.request += 1;
            actions.search = Some(ModulesQuery {
                request: browser.request,
            });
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
        Some(Some(Ok(found))) => found.clone(),
    };
    // Files with a session stay, so that it can be ended.
    let known: BTreeSet<&String> = found.files.iter().collect();
    let others = sessions
        .keys()
        .filter(|file| !file.starts_with('/') && !known.contains(file));
    let files: Vec<&String> = found.files.iter().chain(others).collect();
    if files.is_empty() {
        ui.weak("no files with plexure nodes");
    }
    for file in files {
        let (dir, name) = file.rsplit_once('/').unwrap_or(("", file));
        let font = egui::TextStyle::Button.resolve(ui.style());
        let mut text = LayoutJob::default();
        let color = Color32::PLACEHOLDER;
        text.append(name, 0.0, TextFormat::simple(font.clone(), color));
        if !dir.is_empty() {
            let weak = ui.visuals().weak_text_color();
            text.append(&format!("{dir}/"), 8.0, TextFormat::simple(font, weak));
        }
        let text = text.into();
        file_row(browser, ui, file.clone(), text, current, sessions, actions);
    }
    if found.incomplete {
        ui.weak("Incomplete: there is too much in this folder to search all of it.");
    }
}

/// A file to choose, with the button ending its session if it has one.
fn file_row(
    browser: &mut FileBrowser,
    ui: &mut Ui,
    path: String,
    text: WidgetText,
    current: Option<&str>,
    sessions: &Sessions,
    actions: &mut Actions,
) {
    let selected = current == Some(path.as_str());
    let response = ui
        .horizontal(|ui| {
            let response = ui.selectable_label(selected, text);
            if let Some(memory) = sessions.get(&path) {
                let right = egui::Layout::right_to_left(egui::Align::Center);
                ui.with_layout(right, |ui| {
                    if shutdown_button(ui, &path, memory).clicked() {
                        actions.shutdown = Some(path.clone());
                    }
                });
            }
            response
        })
        .inner;
    response.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, true, format!("open {path}"))
    });
    browser.rows.push((path.clone(), response.rect));
    if response.clicked() {
        actions.file = Some(path);
    }
}
