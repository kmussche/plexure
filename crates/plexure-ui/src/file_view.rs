//! The file browser: a panel to choose the file to show, either from the tree of
//! directories and Python files below the root (a directory is listed when it is
//! opened) or from the list of the files there which define nodes. A filter turns
//! either into a list of the files whose paths match it.

use crate::spinner::spinner;
use crate::{PlexureApp, file_picker, help};
use egui::collapsing_header::CollapsingState;
use egui::text::{LayoutJob, TextFormat};
use egui::{
    CollapsingHeader, Color32, Key, Rect, Response, RichText, Sense, Shape, Stroke, Ui, Vec2,
    WidgetText,
};
use plexure_core::{
    DirQuery, DocQuery, Entry, FileDoc, Found, Listing, Search, SearchQuery, format_bytes, fuzzy,
};
use plexure_core::{UiAction, UiQuery};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// How many matches are listed at most.
const MAX_MATCHES: usize = 200;

#[derive(Debug, Default)]
pub(crate) struct FileBrowser {
    /// The session cannot be asked anything, as of this frame.
    offline: bool,
    pub open: bool,
    /// Whether it shows the files with nodes rather than the tree.
    pub modules: bool,
    /// What was typed to filter the files by.
    filter: String,
    /// The latest search, and its answer once there is one.
    found: Option<(SearchQuery, Option<Result<Found, String>>)>,
    /// The number of the latest query.
    request: u64,
    /// Which directories were opened or closed.
    pub dirs_open: BTreeMap<String, bool>,
    /// Which directories are closed in the list of modules, apart from those of
    /// the tree.
    pub modules_closed: BTreeSet<String>,
    /// The directories asked for, by path; `None` while there is no answer.
    dirs: HashMap<String, Option<Result<Vec<Entry>, String>>>,
    /// The docstrings known, by path; `None` for files without one.
    docs: HashMap<String, Option<String>>,
    /// The file under the pointer.
    hovered: Option<String>,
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
    pub(crate) fn refresh(&mut self) {
        self.dirs.clear();
        self.found = None;
        self.docs.clear();
    }

    pub(crate) fn receive_search(&mut self, search: Search) {
        // Not if it was asked for before refreshing, or for something else.
        if let Some((query, found)) = &mut self.found
            && *query == search.query
        {
            *found = Some(search.found);
        }
    }

    pub(crate) fn receive(&mut self, listing: Listing) {
        // Not if it was asked for before refreshing.
        if let Some(dir) = self.dirs.get_mut(&listing.query.dir) {
            *dir = Some(listing.entries);
        }
    }

    pub(crate) fn receive_doc(&mut self, doc: FileDoc) {
        self.docs.insert(doc.query.file, doc.doc);
    }

    /// Forgets what was listed, for another root with these directories opened or
    /// closed in the tree and closed in the list of modules.
    pub(crate) fn reset(
        &mut self,
        dirs_open: BTreeMap<String, bool>,
        modules_closed: BTreeSet<String>,
    ) {
        self.refresh();
        self.filter.clear();
        self.dirs_open = dirs_open;
        self.modules_closed = modules_closed;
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
    /// To search for files.
    search: Option<SearchQuery>,
    /// The file to show.
    file: Option<String>,
    /// The file whose session to end.
    shutdown: Option<String>,
    /// The file the pointer came to, to ask for its docstring.
    doc: Option<String>,
    /// The file under the pointer.
    hovered: Option<String>,
    /// The rows of files with a docstring, for their tooltips.
    documented: Vec<(Response, String, String)>,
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
            for (name, bytes) in memory.iter().flat_map(|m| &m.workers) {
                lines.push(format!("of which worker {name}: {}", format_bytes(*bytes)));
            }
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
    let offline = app.offline;
    let browser = &mut app.files;
    browser.offline = offline;
    let mut actions = Actions::default();
    ui.horizontal(|ui| {
        // It forgets what there is, to ask again.
        let refresh = ui.add_enabled(!offline, egui::Button::new("🔃 Refresh"));
        refresh.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, !offline, "Refresh"));
        if refresh.clicked() {
            browser.refresh();
        }
        if can_change_root {
            let change = ui.add_enabled(!offline, egui::Button::new("📂"));
            let change = change.on_hover_text("Change the root folder");
            change.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, !offline, "Change root folder")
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
            .on_hover_text("The Python files which define Plexure nodes");
        if modules.clicked() && !browser.modules {
            browser.modules = true;
            // Files may have changed since the last time.
            if !offline {
                browser.found = None;
            }
        }
    });
    let submitted = filter_field(browser, ui);
    ui.separator();
    egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
        if browser.modules || !browser.filter.trim().is_empty() {
            let current = current.as_deref();
            file_list(browser, ui, current, &sessions, submitted, &mut actions);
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
                ui.spacing_mut().item_spacing.x = 0.0;
                let button = ui.add_enabled_ui(!offline, |ui| shutdown_button(ui, file, memory));
                if button.inner.clicked() {
                    actions.shutdown = Some(file.clone());
                }
                let selected = current.as_deref() == Some(file);
                ui.add_enabled(false, egui::Button::selectable(selected, file));
            });
        }
    });

    // Asked for anew each time, as files change.
    if actions.hovered.is_some() && actions.hovered != browser.hovered {
        actions.doc.clone_from(&actions.hovered);
    }
    browser.hovered = actions.hovered.take();

    for (response, path, doc) in std::mem::take(&mut actions.documented) {
        help::tooltip(app, &response, &path, None, &doc);
    }
    // Nothing of what follows can be asked without the session.
    if offline {
        return;
    }
    if let Some(file) = actions.doc
        && let Some(backend) = &mut app.backend
    {
        backend.ask(ui.ctx(), UiQuery::Doc(DocQuery { file }));
    }
    if change_root {
        app.file_picker = Some(file_picker::FilePicker::for_root(&root));
        ui.ctx().request_repaint();
    }
    for dir in actions.list {
        if let Some(backend) = &mut app.backend {
            app.files.dirs.insert(dir.clone(), None);
            backend.ask(ui.ctx(), UiQuery::Dir(DirQuery { dir }));
        }
    }
    if let Some(query) = actions.search
        && let Some(backend) = &mut app.backend
    {
        app.files.found = Some((query, None));
        backend.ask(ui.ctx(), UiQuery::Search(query));
    }
    if let Some(file) = actions.shutdown
        && let Some(backend) = &mut app.backend
    {
        backend.send(ui.ctx(), UiAction::Shutdown { file });
        ui.ctx().request_repaint();
    }
    if let Some(file) = actions.file
        && let Some(backend) = &mut app.backend
    {
        backend.send(ui.ctx(), UiAction::OpenFile { file });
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
        None | Some(None) if browser.offline => {
            ui.weak("offline");
            return;
        }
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
            let default_open =
                browser.dirs_open.get(&child).copied().unwrap_or_else(|| {
                    current.is_some_and(|c| c.starts_with(&format!("{child}/")))
                });
            let header = ui.scope(|ui| {
                ui.spacing_mut().indent = folder_indent(ui);
                CollapsingHeader::new(format!("{}/", entry.name))
                    .id_salt(("files", &child))
                    .default_open(default_open)
                    .show(ui, |ui| {
                        directory(browser, ui, &child, current, sessions, actions);
                    })
            });
            let header = header.inner;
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

/// The name of a folder starts where those of the files do: after the slot of their
/// button and the padding inside it. Its contents are indented as much.
fn folder_indent(ui: &Ui) -> f32 {
    slot_width(ui) + ui.spacing().button_padding.x
}

/// The field to filter by; whether Enter was pressed in it.
fn filter_field(browser: &mut FileBrowser, ui: &mut Ui) -> bool {
    ui.horizontal(|ui| {
        let was_empty = browser.filter.trim().is_empty();
        let clear = !browser.filter.is_empty() && {
            let right = ui.small_button("✖").on_hover_text("Clear the filter");
            right.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, "Clear the filter")
            });
            right.clicked()
        };
        let edit = egui::TextEdit::singleline(&mut browser.filter)
            // Its own, as the button coming and going would change an automatic one.
            .id(egui::Id::unique("files filter"))
            .hint_text("Filter by name")
            .desired_width(f32::INFINITY);
        let response = ui.add(edit);
        response
            .widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "Filter files"));
        let escaped = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Escape));
        if clear || escaped {
            browser.filter.clear();
        }
        // Files may have changed since the last time they were searched.
        let asks = !browser.offline && !browser.modules;
        if was_empty && !browser.filter.trim().is_empty() && asks {
            browser.found = None;
        }
        response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter))
    })
    .inner
}

/// The files found by a search: those matching the filter, the best first, or
/// without one all, by name. `submitted` chooses the first.
fn file_list(
    browser: &mut FileBrowser,
    ui: &mut Ui,
    current: Option<&str>,
    sessions: &Sessions,
    submitted: bool,
    actions: &mut Actions,
) {
    let nodes_only = browser.modules;
    let found = match &browser.found {
        Some((query, found)) if query.nodes_only == nodes_only => match found {
            None if browser.offline => {
                ui.weak("offline");
                return;
            }
            None => {
                spinner(ui);
                return;
            }
            Some(Err(error)) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
                return;
            }
            Some(Ok(found)) => found.clone(),
        },
        _ if browser.offline => {
            ui.weak("offline");
            return;
        }
        _ => {
            browser.request += 1;
            actions.search = Some(SearchQuery {
                request: browser.request,
                nodes_only,
            });
            spinner(ui);
            return;
        }
    };
    // Files with a session stay, so that it can be ended.
    let known: BTreeSet<&str> = found.files.iter().map(String::as_str).collect();
    let others = sessions
        .keys()
        .map(String::as_str)
        .filter(|file| !file.starts_with('/') && !known.contains(file));
    let files = found.files.iter().map(String::as_str).chain(others);
    let filter = browser.filter.trim().to_owned();
    let matches = if filter.is_empty() {
        files
            .map(|path| fuzzy::Match {
                path,
                chars: Vec::new(),
            })
            .collect()
    } else {
        fuzzy::rank(&filter, files)
    };
    if matches.is_empty() {
        ui.weak(if !filter.is_empty() {
            "no matching files"
        } else {
            "no files with Plexure nodes"
        });
    }
    if submitted
        && !filter.is_empty()
        && let Some(best) = matches.first()
    {
        actions.file = Some(best.path.to_owned());
    }
    if filter.is_empty() {
        // Without a filter all, which are few if they define nodes.
        by_directory(browser, ui, current, sessions, &matches, actions);
    } else {
        let shown = matches.len().min(MAX_MATCHES);
        for found in &matches[..shown] {
            let text = path_text(ui, found).into();
            let path = found.path.to_owned();
            file_row(browser, ui, path, text, current, sessions, actions);
        }
        if shown < matches.len() {
            ui.weak(format!("{} more match", matches.len() - shown));
        }
    }
    if found.incomplete {
        ui.weak("Incomplete: there is too much in this folder to search all of it.");
    }
}

/// The files without a filter, under a heading per directory which closes and opens
/// it: the directories sorted by path (the root's own files first, under none), the
/// files by name in each.
fn by_directory(
    browser: &mut FileBrowser,
    ui: &mut Ui,
    current: Option<&str>,
    sessions: &Sessions,
    matches: &[fuzzy::Match],
    actions: &mut Actions,
) {
    let mut groups: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for found in matches {
        let dir = found.path.rfind('/').map_or("", |i| &found.path[..i]);
        groups.entry(dir).or_default().push(found.path);
    }
    for (dir, mut files) in groups {
        files.sort_unstable();
        let mut contents = |browser: &mut FileBrowser, ui: &mut Ui| {
            for &path in &files {
                let name = path.rsplit('/').next().unwrap_or(path);
                file_row(
                    browser,
                    ui,
                    path.to_owned(),
                    name.into(),
                    current,
                    sessions,
                    actions,
                );
            }
        };
        if dir.is_empty() {
            contents(browser, ui);
            continue;
        }
        let heading = format!("{dir}/");
        let open = !browser.modules_closed.contains(dir);
        // Its row comes before those of its files, which are drawn inside.
        let row = browser.rows.len();
        let header = ui.scope(|ui| {
            ui.spacing_mut().indent = folder_indent(ui);
            CollapsingHeader::new(RichText::new(&heading).strong())
                .id_salt(("modules", dir))
                // Kept here, not by egui, which would share it between roots.
                .open(Some(open))
                .show(ui, |ui| contents(browser, ui))
        });
        let response = header.inner.header_response;
        if response.clicked() {
            if open {
                browser.modules_closed.insert(dir.to_owned());
            } else {
                browser.modules_closed.remove(dir);
            }
            ui.ctx().request_repaint();
        }
        browser.rows.insert(row, (heading, response.rect));
    }
}

/// The name of a file followed by its directory, with what matched marked.
fn path_text(ui: &Ui, found: &fuzzy::Match) -> LayoutJob {
    let font = egui::TextStyle::Button.resolve(ui.style());
    let plain = |color| TextFormat::simple(font.clone(), color);
    let mut text = LayoutJob::default();
    // Where the name starts, in characters.
    let (dir, name) = found
        .path
        .split_at(found.path.rfind('/').map_or(0, |i| i + 1));
    let start = dir.chars().count();
    let parts = [
        (name, start, Color32::PLACEHOLDER, 0.0),
        (dir, 0, ui.visuals().weak_text_color(), 8.0),
    ];
    for (part, offset, color, mut space) in parts {
        for (i, c) in part.chars().enumerate() {
            let at = (offset + i) as u32;
            let format = if found.chars.binary_search(&at).is_ok() {
                plain(ui.visuals().warn_fg_color)
            } else {
                plain(color)
            };
            text.append(c.encode_utf8(&mut [0; 4]), space, format);
            space = 0.0;
        }
    }
    text
}

/// The width of the button ending a session, which files without one leave empty.
fn slot_width(ui: &Ui) -> f32 {
    ui.spacing().interact_size.y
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
            // The margin around the power symbol and the padding of the name suffice.
            ui.spacing_mut().item_spacing.x = 0.0;
            // In front of the name, or an empty slot of its width, so that names line up.
            if let Some(memory) = sessions.get(&path) {
                let button =
                    ui.add_enabled_ui(!browser.offline, |ui| shutdown_button(ui, &path, memory));
                if button.inner.clicked() {
                    actions.shutdown = Some(path.clone());
                }
            } else {
                let size = Vec2::splat(slot_width(ui));
                ui.allocate_exact_size(size, Sense::hover());
            }
            let button = egui::Button::selectable(selected, text);
            ui.add_enabled(!browser.offline, button)
        })
        .inner;
    response.widget_info(|| {
        let enabled = !browser.offline;
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("open {path}"))
    });
    browser.rows.push((path.clone(), response.rect));
    if response.contains_pointer() {
        actions.hovered = Some(path.clone());
    }
    if let Some(Some(doc)) = browser.docs.get(&path) {
        actions
            .documented
            .push((response.clone(), path.clone(), doc.clone()));
    }
    if response.clicked() {
        actions.file = Some(path);
    }
}
