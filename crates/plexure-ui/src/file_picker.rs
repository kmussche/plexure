//! The one window picking a file or a folder, where the node functions run (the
//! machine of the session, not that of the browser): the value of a
//! `pathlib.Path` parameter, the root, the base directory of exports, and a place
//! to save a file under a name.
//!
//! It works like the file dialogs of desktops do: a breadcrumb of the folder, a
//! path to type (typing a folder lists it, Tab completes a name, Enter picks a
//! file or enters a folder), folders first, a filter, arrow keys, double-click,
//! Escape, and the places last picked from. Listings come from the session as
//! [`UiQuery::Paths`], which refuses what is outside the root to those who may not
//! change it.

use crate::jobs_view::BaseOf;
use crate::spinner::spinner;
use crate::tab_values::Dest;
use crate::{PlexureApp, pick_list};
use egui::text::{CCursor, CCursorRange};
use egui::{Context, Key, Modifiers, Ui};
use plexure_core::{Entry, Limits, ParamKey, PathListing, PathQuery, PathType, UiQuery};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// How many places are kept per kind.
const MOST_PLACES: usize = 10;

/// What a folder was picked for, which tells whose history it is in.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub(crate) enum PlaceKind {
    /// The root folder.
    Root,
    /// The value of a parameter.
    Path,
    /// What exports are written to.
    Export,
}

/// The folders picked from before, the latest first, by what they were for.
pub(crate) type Places = BTreeMap<PlaceKind, Vec<String>>;

/// Puts `folder` first among the places of `kind`.
pub(crate) fn note_place(places: &mut Places, kind: PlaceKind, folder: &str) {
    let list = places.entry(kind).or_default();
    list.retain(|p| p != folder);
    list.insert(0, folder.to_owned());
    list.truncate(MOST_PLACES);
}

/// What can be picked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Mode {
    File,
    Folder,
    /// Either of them.
    Either,
    /// A name for a new file in a folder.
    Save,
}

/// What the path chosen is for.
#[derive(Clone, Debug)]
pub(crate) enum Purpose {
    /// The value of a parameter: in the inputs or a tab.
    Parameter { dest: Dest, key: ParamKey },
    /// The root of the session.
    Root,
    /// The base directory of an export, as the full path of the folder.
    ExportFolder(BaseOf),
    /// The file of an export: its folder and its name.
    ExportFile,
}

impl Purpose {
    fn kind(&self) -> PlaceKind {
        match self {
            Self::Parameter { .. } => PlaceKind::Path,
            Self::Root => PlaceKind::Root,
            Self::ExportFolder(_) | Self::ExportFile => PlaceKind::Export,
        }
    }
}

/// What was picked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Picked {
    /// The file or folder; in save mode the folder.
    pub path: String,
    /// In save mode the name of the file in the folder.
    pub name: Option<String>,
    /// The folder to remember: the one picked, or the one the file is in.
    pub folder: String,
}

/// What the picker needs to know of the session.
pub(crate) struct Around<'a> {
    /// The root, as the session has it.
    pub root: Option<&'a str>,
    /// Anywhere may be browsed, so that the home folder is a place.
    pub free: bool,
    /// The places of the kind picked.
    pub recent: &'a [String],
    pub offline: bool,
}

/// What a frame of the picker asks for.
#[derive(Default)]
pub(crate) struct Step {
    /// A listing to ask the session for.
    pub ask: Option<PathQuery>,
    /// A place to take out of the history.
    pub forget: Option<String>,
    /// `Some(None)` if closed without picking.
    pub done: Option<Option<Picked>>,
}

#[derive(Debug)]
pub(crate) struct FilePicker {
    pub(crate) purpose: Purpose,
    mode: Mode,
    id: egui::Id,
    title: String,
    /// The graph the parameter is of, if it is one.
    pub(crate) graph_version: Option<u64>,
    /// Paths of the picks are absolute, else relative to where the node
    /// functions run when they are below it.
    absolute: bool,
    /// What the files may be called, and what is picked.
    limits: Limits,
    /// What the path field says.
    field: String,
    /// What to list.
    wanted: PathQuery,
    /// What was last asked for.
    asked: Option<PathQuery>,
    found: Option<PathListing>,
    filter: String,
    /// The name of the entry which is selected.
    selected: Option<String>,
    /// The name of the file to save.
    name: String,
    /// Nothing was listed yet, so that a folder which is not there makes way for
    /// the one to start in.
    first: bool,
    /// The first frame, which puts the cursor in the filter.
    fresh: bool,
    /// The selection was moved with the keys: scroll to it.
    moved: bool,
    /// The rows of the listing, as last drawn.
    rows: Vec<egui::Id>,
}

/// The folder to start in for the value `value`.
pub(crate) fn folder_of(value: &str) -> &str {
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

/// `dir` as a folder to type: with a `/` at its end, unless it is the working
/// directory.
fn slash(dir: &str) -> String {
    match dir {
        "" => String::new(),
        _ if dir.ends_with('/') => dir.to_owned(),
        _ => format!("{dir}/"),
    }
}

/// The folder a path being typed is in: all up to its last `/`.
fn dir_of(field: &str) -> &str {
    field.rfind('/').map_or("", |end| &field[..=end])
}

/// The name being typed: what follows the last `/`.
fn name_of(field: &str) -> &str {
    field.rfind('/').map_or(field, |end| &field[end + 1..])
}

/// What Tab makes of the path being typed: the name continued as far as the
/// entries agree, with a `/` after the only one if it is a folder.
fn complete(field: &str, entries: &[&Entry]) -> Option<String> {
    let typed = name_of(field);
    let mut matching = entries.iter().filter(|e| e.name.starts_with(typed));
    let first = matching.next()?;
    let mut common: Vec<char> = first.name.chars().collect();
    let mut only = true;
    for entry in matching {
        only = false;
        let same = common
            .iter()
            .zip(entry.name.chars())
            .take_while(|(a, b)| **a == *b)
            .count();
        common.truncate(same);
    }
    let name: String = common.into_iter().collect();
    if name == typed && !(only && first.is_dir) {
        return None;
    }
    let end = if only && first.is_dir { "/" } else { "" };
    Some(format!("{}{name}{end}", dir_of(field)))
}

/// The parts of the folder `path`, each with the folder it leads to; with `top`
/// the highest folder one may go to, which then is the first part.
fn crumbs(path: &str, top: Option<&str>) -> Vec<(String, String)> {
    let path = match path.trim_end_matches('/') {
        "" => "/",
        trimmed => trimmed,
    };
    let top = top.map(|t| t.trim_end_matches('/')).filter(|t| {
        !t.is_empty() && (path == *t || path.strip_prefix(*t).is_some_and(|r| r.starts_with('/')))
    });
    let mut parts = Vec::new();
    let mut at = String::new();
    let below = match top {
        Some(top) => {
            let name = top.rsplit('/').next().unwrap_or(top);
            parts.push((name.to_owned(), top.to_owned()));
            at = top.to_owned();
            &path[top.len()..]
        }
        None => {
            parts.push(("/".to_owned(), "/".to_owned()));
            path
        }
    };
    for name in below.split('/').filter(|n| !n.is_empty()) {
        at = format!("{at}/{name}");
        parts.push((name.to_owned(), at.clone()));
    }
    parts
}

impl FilePicker {
    /// Picks the value of a parameter, starting in the folder of `value`.
    pub fn for_parameter(
        dest: Dest,
        key: ParamKey,
        graph_version: u64,
        label: &str,
        limits: Limits,
        value: Option<&str>,
    ) -> Self {
        let mode = match limits.path_type() {
            PathType::File => Mode::File,
            PathType::Directory => Mode::Folder,
            PathType::Both => Mode::Either,
        };
        // A folder is started in itself, a file in the folder it is in.
        let value = value.unwrap_or_default();
        let dir = match mode {
            Mode::Folder => value,
            _ => folder_of(value),
        }
        .to_owned();
        let purpose = Purpose::Parameter { dest, key };
        let mut picker = Self::starting(purpose, mode, format!("Pick {label}"), dir, limits);
        picker.graph_version = Some(graph_version);
        picker
    }

    /// Picks the root, starting in `root`.
    pub fn for_root(root: &str) -> Self {
        let mut picker = Self::starting(
            Purpose::Root,
            Mode::Folder,
            "Change root folder".to_owned(),
            root.to_owned(),
            Limits::default(),
        );
        picker.absolute = true;
        picker
    }

    /// Picks the base directory of the exports of `goes`, starting in `dir`.
    pub fn for_export_folder(graph_version: u64, dir: String, goes: BaseOf) -> Self {
        let purpose = Purpose::ExportFolder(goes);
        let title = "Pick the folder".to_owned();
        let mut picker = Self::starting(purpose, Mode::Folder, title, dir, Limits::default());
        picker.graph_version = Some(graph_version);
        picker.absolute = true;
        picker
    }

    /// Picks a name for a file in a folder, which may end in one of
    /// `extensions` (the first is added to a name which does not).
    pub fn for_saving(purpose: Purpose, title: &str, dir: &str, extensions: &[&str]) -> Self {
        let limits = Limits {
            extensions: extensions.iter().map(|e| (*e).to_owned()).collect(),
            ..Limits::default()
        };
        let mut picker = Self::starting(
            purpose,
            Mode::Save,
            title.to_owned(),
            dir.to_owned(),
            limits,
        );
        picker.absolute = true;
        picker
    }

    fn starting(purpose: Purpose, mode: Mode, title: String, dir: String, limits: Limits) -> Self {
        let dir = slash(&dir);
        Self {
            purpose,
            mode,
            id: egui::Id::unique("file picker"),
            title,
            graph_version: None,
            absolute: false,
            limits,
            field: dir.clone(),
            wanted: PathQuery { dir, hidden: false },
            asked: None,
            found: None,
            filter: String::new(),
            selected: None,
            name: String::new(),
            first: true,
            fresh: true,
            moved: false,
            rows: Vec::new(),
        }
    }

    pub fn kind(&self) -> PlaceKind {
        self.purpose.kind()
    }

    pub fn receive(&mut self, mut listing: PathListing) {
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
        if listing.entries.is_ok() && self.field == slash(&listing.query.dir) {
            self.field = slash(&listing.path);
            listing.query.dir.clone_from(&self.field);
            self.wanted.dir.clone_from(&self.field);
            self.asked = Some(self.wanted.clone());
        }
        self.found = Some(listing);
    }

    /// Lists another folder.
    fn go(&mut self, dir: String) {
        let dir = slash(&dir);
        self.field.clone_from(&dir);
        self.wanted.dir = dir;
        self.asked = None;
        self.found = None;
        self.filter.clear();
        self.selected = None;
    }

    /// The listing of the folder the path field names, once it is there.
    fn listing(&self) -> Option<&PathListing> {
        let found = self.found.as_ref()?;
        (found.query.dir == dir_of(&self.field)).then_some(found)
    }

    /// Whether a file is shown: if it may be picked, or saved over.
    fn shows_files(&self) -> bool {
        self.mode != Mode::Folder
    }

    /// What can be picked, or leads to it, in the folder listed.
    fn shown(&self) -> Vec<&Entry> {
        let Some(Ok(entries)) = self.found.as_ref().map(|f| &f.entries) else {
            return Vec::new();
        };
        entries
            .iter()
            .filter(|e| e.is_dir || (self.shows_files() && self.limits.has_extension(&e.name)))
            .collect()
    }

    /// The path of the entry `name` of the folder listed.
    fn path_of(&self, found: &PathListing, name: &str) -> String {
        let folder = found.path.trim_end_matches('/');
        format!("{folder}/{name}")
    }

    /// The text a pick of the entry `name` (or of the folder itself) is made
    /// into.
    fn value_of(&self, found: &PathListing, name: Option<&str>) -> String {
        if self.absolute {
            return match (name, found.path.trim_end_matches('/')) {
                (Some(name), folder) => format!("{folder}/{name}"),
                (None, "") => "/".to_owned(),
                (None, folder) => folder.to_owned(),
            };
        }
        match name {
            Some(name) => format!("{}{name}", found.prefix),
            None => folder_value(&found.prefix),
        }
    }

    /// The name to save under: with an extension it may have.
    fn saved_name(&self) -> Option<String> {
        let name = self.name.trim();
        if name.is_empty() || name.contains('/') {
            return None;
        }
        let ends_well = self.limits.extensions.is_empty() || self.limits.has_extension(name);
        match (ends_well, self.limits.extensions.first()) {
            (false, Some(extension)) => Some(format!("{name}{extension}")),
            _ => Some(name.to_owned()),
        }
    }

    /// What the button picks, if it may.
    fn pick(&self) -> Option<Picked> {
        let found = self.found.as_ref().filter(|f| f.entries.is_ok())?;
        let entries = self.shown();
        let selected = self
            .selected
            .as_deref()
            .and_then(|n| entries.iter().find(|e| e.name == n));
        // What is being typed after the folder is not the folder yet.
        let here = self.listing().is_some() && name_of(&self.field).is_empty();
        let folder = |name: Option<&str>| {
            let path = match name {
                Some(name) => self.path_of(found, name),
                None => found.path.clone(),
            };
            Picked {
                path: self.value_of(found, name),
                name: None,
                folder: path,
            }
        };
        match (self.mode, selected) {
            (Mode::Save, _) => {
                self.listing()?;
                let name = self.saved_name()?;
                let mut picked = folder(None);
                picked.name = Some(name);
                Some(picked)
            }
            (Mode::File, Some(entry)) if !entry.is_dir => {
                let mut picked = folder(Some(&entry.name));
                picked.folder = found.path.clone();
                Some(picked)
            }
            (Mode::Folder | Mode::Either, Some(entry))
                if entry.is_dir || self.mode == Mode::Either =>
            {
                let mut picked = folder(Some(&entry.name));
                if !entry.is_dir {
                    picked.folder = found.path.clone();
                }
                Some(picked)
            }
            (Mode::Folder | Mode::Either, _) if here => Some(folder(None)),
            _ => None,
        }
    }

    /// Opens a folder, or picks (or, in save mode, takes the name of) a file.
    fn open(&mut self, name: &str) -> Option<Picked> {
        let found = self.found.clone()?;
        let entry = self.shown().into_iter().find(|e| e.name == name)?.clone();
        if entry.is_dir {
            self.go(self.path_of(&found, name));
            return None;
        }
        self.selected = Some(entry.name.clone());
        if self.mode == Mode::Save {
            self.name = entry.name;
            return None;
        }
        self.pick()
    }

    /// Enter in the path field: opens what is typed, or lists it.
    fn enter_path(&mut self) -> Option<Picked> {
        let name = name_of(&self.field).to_owned();
        if name.is_empty() {
            return None;
        }
        let exact = self.listing().is_some() && self.shown().iter().any(|e| e.name == name);
        if exact {
            return self.open(&name);
        }
        // A new file to save, in the folder typed.
        if self.mode == Mode::Save && self.listing().is_some() {
            self.name = name;
            self.field = dir_of(&self.field).to_owned();
            return None;
        }
        self.go(self.field.clone());
        None
    }

    /// Moves the selection by `by` among `names` (the entries shown).
    fn step_selection(&mut self, names: &[String], by: isize) {
        if names.is_empty() {
            return;
        }
        let at = self
            .selected
            .as_ref()
            .and_then(|s| names.iter().position(|n| n == s));
        let to = match at {
            None if by > 0 => 0,
            None => names.len() - 1,
            Some(at) => at.saturating_add_signed(by).min(names.len() - 1),
        };
        self.selected = Some(names[to].clone());
        self.moved = true;
    }

    /// Draws the window; says what it asks for and what was done.
    pub fn ui(&mut self, ctx: &Context, around: &Around) -> Step {
        let mut step = Step::default();
        if !around.offline && self.asked.as_ref() != Some(&self.wanted) {
            self.asked = Some(self.wanted.clone());
            step.ask = Some(self.wanted.clone());
        }
        let mut open = true;
        egui::Window::new(self.title.clone())
            .id(self.id)
            .collapsible(false)
            .default_width(640.0)
            .default_pos(ctx.content_rect().center() - egui::vec2(320.0, 240.0))
            .open(&mut open)
            .show(ctx, |ui| {
                ui.horizontal_top(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width(150.0);
                        self.places(ui, around, &mut step);
                    });
                    ui.separator();
                    ui.vertical(|ui| {
                        ui.set_min_width(440.0);
                        self.main(ui, around, &mut step);
                    });
                });
            });
        if !open || ctx.input(|i| i.key_pressed(Key::Escape)) {
            step.done = Some(None);
        }
        step
    }

    fn places(&mut self, ui: &mut Ui, around: &Around, step: &mut Step) {
        ui.strong("Places");
        if around.free && ui.selectable_label(false, "🏠 Home").clicked() {
            self.go("~".to_owned());
        }
        if let Some(root) = around.root
            && ui.selectable_label(false, "Root folder").clicked()
        {
            self.go(root.to_owned());
        }
        if around.recent.is_empty() {
            return;
        }
        ui.separator();
        ui.strong("Recent");
        for path in around.recent {
            ui.horizontal(|ui| {
                let remove = ui
                    .small_button("✖")
                    .on_hover_text("Remove from the history");
                remove.widget_info(|| {
                    let label = format!("remove {path} from the history");
                    egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                });
                if remove.clicked() {
                    step.forget = Some(path.clone());
                }
                let row = ui.add(egui::Button::selectable(false, path).truncate());
                if row.clicked() {
                    self.go(path.clone());
                }
            });
        }
    }

    fn main(&mut self, ui: &mut Ui, around: &Around, step: &mut Step) {
        let ctx = ui.ctx().clone();
        let path_id = self.id.with("path");
        let name_id = self.id.with("name");
        let editing = ctx.memory(|m| m.has_focus(path_id) || m.has_focus(name_id));

        // The entries shown, as the filter had it before this frame.
        let shown: Vec<Entry> = self.shown().into_iter().cloned().collect();
        let labels: Vec<String> = shown
            .iter()
            .map(|e| match e.is_dir {
                true => format!("{}/", e.name),
                false => e.name.clone(),
            })
            .collect();
        let matches = pick_list::matching(&self.filter, &labels);
        let order: Vec<String> = matches
            .iter()
            .map(|(i, _)| shown[*i].name.clone())
            .collect();

        // Keys of the list, unless something else is being typed.
        let mut picked = None;
        if !editing {
            let down = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowDown));
            let up = ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::ArrowUp));
            if down {
                self.step_selection(&order, 1);
            }
            if up {
                self.step_selection(&order, -1);
            }
        }
        // Enter opens what is selected, where it is not for something else.
        let on_list = ctx.memory(|m| m.focused().is_none_or(|id| self.rows.contains(&id)));
        let mut activate = on_list && ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Enter));
        self.rows.clear();

        // The way up and the folder, as a breadcrumb.
        let found = self.found.clone();
        let top = found.as_ref().and_then(|f| f.top.clone());
        ui.horizontal_wrapped(|ui| {
            let parent = found.as_ref().and_then(|f| f.parent.clone());
            let up = ui.add_enabled(parent.is_some(), egui::Button::new("⬆"));
            up.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, parent.is_some(), "parent folder")
            });
            if up.on_hover_text("Parent folder").clicked()
                && let Some(parent) = parent
            {
                self.go(parent);
            }
            if let Some(found) = found.as_ref().filter(|f| f.entries.is_ok()) {
                for (i, (name, path)) in crumbs(&found.path, top.as_deref()).into_iter().enumerate()
                {
                    if i > 0 {
                        ui.weak("›");
                    }
                    let part = ui.add(egui::Button::new(&name).frame(false));
                    part.widget_info(|| {
                        let label = format!("folder {name}");
                        egui::WidgetInfo::labeled(egui::Role::Button, true, label)
                    });
                    if part.clicked() {
                        self.go(path);
                    }
                }
            }
        });

        // The path to type.
        let completed = if ctx.memory(|m| m.has_focus(path_id)) {
            ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Tab))
                .then(|| {
                    let shown: Vec<&Entry> = match self.listing() {
                        Some(_) => shown.iter().collect(),
                        None => Vec::new(),
                    };
                    complete(&self.field, &shown)
                })
                .flatten()
        } else {
            None
        };
        if let Some(text) = &completed {
            self.field.clone_from(text);
            if let Some(mut state) = egui::TextEdit::load_state(&ctx, path_id) {
                let end = CCursor::new(text.chars().count());
                state.cursor.set_char_range(Some(CCursorRange::one(end)));
                state.store(&ctx, path_id);
            }
        }
        let edit = egui::TextEdit::singleline(&mut self.field)
            .id(path_id)
            .hint_text("path of a folder")
            .lock_focus(true)
            .desired_width(f32::INFINITY);
        let field = ui.add(edit);
        field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "path"));
        if field.changed() || completed.is_some() {
            let dir = dir_of(&self.field).to_owned();
            if dir != self.wanted.dir {
                self.wanted.dir = dir;
            }
        }
        if field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            picked = picked.take().or_else(|| self.enter_path());
        }

        // The filter, and what to list.
        ui.horizontal(|ui| {
            let edit = egui::TextEdit::singleline(&mut self.filter)
                .hint_text("Filter by name")
                .desired_width(ui.available_width() - 110.0);
            let filter = ui.add(edit);
            filter.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::TextInput, true, "filter by name")
            });
            if std::mem::take(&mut self.fresh) {
                filter.request_focus();
            }
            if filter.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                activate = true;
            }
            if ui.checkbox(&mut self.wanted.hidden, "Hidden").changed() {
                self.found = None;
            }
        });
        ui.separator();

        // The listing.
        let usable = found
            .as_ref()
            .filter(|f| f.entries.is_ok() && !around.offline);
        let mut opened = None;
        match &found {
            None => {
                if around.offline {
                    ui.weak("offline");
                } else {
                    spinner(ui);
                }
            }
            Some(PathListing {
                entries: Err(error),
                ..
            }) => {
                ui.colored_label(ui.visuals().error_fg_color, error);
            }
            Some(found) => {
                egui::ScrollArea::vertical()
                    .id_salt(self.id.with("rows"))
                    .max_height(260.0)
                    .auto_shrink([false, true])
                    .show(ui, |ui| {
                        if matches.is_empty() {
                            ui.weak("nothing to pick in here");
                        }
                        for (i, matched) in &matches {
                            let entry = &shown[*i];
                            let text = pick_list::marked(ui, &labels[*i], matched);
                            let chosen = self.selected.as_deref() == Some(&entry.name);
                            let row = ui.add_enabled(
                                !around.offline,
                                egui::Button::selectable(chosen, text),
                            );
                            self.rows.push(row.id);
                            row.widget_info(|| {
                                let label = format!("pick {}", labels[*i]);
                                egui::WidgetInfo::labeled(
                                    egui::Role::Button,
                                    !around.offline,
                                    label,
                                )
                            });
                            if chosen && std::mem::take(&mut self.moved) {
                                row.scroll_to_me(None);
                            }
                            if row.double_clicked() {
                                opened = Some(entry.name.clone());
                            } else if row.clicked() {
                                self.selected = Some(entry.name.clone());
                                if self.mode == Mode::Save && !entry.is_dir {
                                    self.name.clone_from(&entry.name);
                                }
                            }
                        }
                        if found.incomplete {
                            ui.weak(
                                "Incomplete: there is too much in this folder to list all of it.",
                            );
                        }
                    });
            }
        }
        if activate {
            let target = self
                .selected
                .clone()
                .filter(|s| order.contains(s))
                .or_else(|| {
                    (!self.filter.trim().is_empty())
                        .then(|| order.first().cloned())
                        .flatten()
                });
            opened = opened.or(target);
        }
        if let Some(name) = opened {
            picked = picked.take().or_else(|| self.open(&name));
        }

        // The name of the file to save.
        if self.mode == Mode::Save {
            ui.horizontal(|ui| {
                ui.label("Name");
                let edit = egui::TextEdit::singleline(&mut self.name)
                    .id(name_id)
                    .hint_text("name of the file")
                    .desired_width(f32::INFINITY);
                let name = ui.add(edit);
                name.widget_info(|| {
                    egui::WidgetInfo::labeled(egui::Role::TextInput, true, "name of the file")
                });
                if name.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
                    picked = picked
                        .take()
                        .or_else(|| self.pick().filter(|_| usable.is_some()));
                }
            });
        }

        // The buttons.
        ui.separator();
        let replaces = self.mode == Mode::Save
            && self
                .saved_name()
                .zip(usable)
                .is_some_and(|(name, f)| {
                    matches!(&f.entries, Ok(entries) if entries.iter().any(|e| e.name == name && !e.is_dir))
                });
        let label = match (self.mode, replaces) {
            (Mode::File, _) => "Pick file",
            (Mode::Folder, _) => "Pick folder",
            (Mode::Either, _) => "Pick",
            (Mode::Save, false) => "Save",
            (Mode::Save, true) => "Replace",
        };
        ui.horizontal(|ui| {
            let candidate = self.pick().filter(|_| usable.is_some());
            if ui
                .add_enabled(candidate.is_some(), egui::Button::new(label))
                .clicked()
            {
                picked = picked.take().or(candidate);
            }
            if ui.button("Cancel").clicked() {
                step.done = Some(None);
            }
            if replaces {
                ui.weak("A file of this name is there and will be replaced.");
            }
        });
        if let Some(picked) = picked {
            step.done = Some(Some(picked));
        }
    }
}

/// Shows the picker, if there is one, and does what it picked.
pub(crate) fn show(app: &mut PlexureApp, ctx: &Context) {
    let Some(mut picker) = app.file_picker.take() else {
        return;
    };
    let gone = match picker.purpose {
        Purpose::Root => !app.snapshot.can_change_root,
        _ => picker.graph_version != Some(app.snapshot.graph_version),
    };
    if gone {
        return;
    }
    let kind = picker.kind();
    let current = app.snapshot.root.clone();
    let recent: Vec<String> = app
        .recent_places
        .get(&kind)
        .into_iter()
        .flatten()
        .filter(|p| kind != PlaceKind::Root || Some(*p) != current.as_ref())
        .cloned()
        .collect();
    let around = Around {
        root: current.as_deref(),
        free: app.snapshot.can_change_root,
        recent: &recent,
        offline: app.offline,
    };
    let step = picker.ui(ctx, &around);
    if let Some(query) = step.ask
        && let Some(backend) = &mut app.backend
    {
        backend.ask(ctx, UiQuery::Paths(query));
    }
    if let Some(path) = &step.forget {
        if let Some(list) = app.recent_places.get_mut(&kind) {
            list.retain(|p| p != path);
        }
        ctx.request_repaint();
    }
    match step.done {
        None => app.file_picker = Some(picker),
        Some(None) => ctx.request_repaint(),
        Some(Some(picked)) => {
            note_place(&mut app.recent_places, kind, &picked.folder);
            deliver(app, ctx, &picker.purpose, picked);
            ctx.request_repaint();
        }
    }
}

/// Does what a pick was for.
fn deliver(app: &mut PlexureApp, ctx: &Context, purpose: &Purpose, picked: Picked) {
    match purpose {
        Purpose::Parameter { dest, key } => {
            app.drafts.remove(&(dest.clone(), *key));
            app.enter(ctx, dest, *key, Some(picked.path));
        }
        Purpose::Root => {
            if let Some(backend) = &mut app.backend {
                backend.send(
                    ctx,
                    plexure_core::UiAction::ChangeRoot { root: picked.path },
                );
            }
        }
        Purpose::ExportFolder(BaseOf::Job) => crate::jobs_view::base_chosen(app, &picked.path),
        Purpose::ExportFolder(BaseOf::Export) => {
            crate::export_dialog::base_chosen(app, &picked.path);
        }
        Purpose::ExportFile => {
            let name = picked.name.unwrap_or_default();
            crate::export_dialog::file_chosen(app, &picked.path, &name);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(name: &str, is_dir: bool) -> Entry {
        Entry {
            name: name.into(),
            is_dir,
        }
    }

    #[test]
    fn values_stand_for_folders() {
        assert_eq!(folder_of("a/b/c.csv"), "a/b");
        assert_eq!(folder_of("c.csv"), "");
        assert_eq!(folder_of("/c.csv"), "/");
        assert_eq!(folder_value(""), ".");
        assert_eq!(folder_value("a/b/"), "a/b");
        assert_eq!(folder_value("/"), "/");
    }

    #[test]
    fn a_path_has_a_folder_and_a_name() {
        assert_eq!((dir_of("/a/b/c"), name_of("/a/b/c")), ("/a/b/", "c"));
        assert_eq!((dir_of("/a/"), name_of("/a/")), ("/a/", ""));
        assert_eq!((dir_of("c"), name_of("c")), ("", "c"));
        assert_eq!((dir_of("/"), name_of("/")), ("/", ""));
        assert_eq!(slash("a"), "a/");
        assert_eq!(slash("/"), "/");
        assert_eq!(slash(""), "");
    }

    #[test]
    fn names_are_completed() {
        let (data, dates, notes) = (
            entry("data", true),
            entry("dates", true),
            entry("notes.txt", false),
        );
        let all = [&data, &dates, &notes];
        // As far as they agree.
        assert_eq!(complete("/w/d", &all).as_deref(), Some("/w/dat"));
        // Not further.
        assert_eq!(complete("/w/dat", &all), None);
        // The only one, a folder: entered.
        assert_eq!(complete("/w/da", &[&data]).as_deref(), Some("/w/data/"));
        assert_eq!(complete("n", &all).as_deref(), Some("notes.txt"));
        assert_eq!(complete("/w/x", &all), None);
        // A complete name of a folder gets its slash.
        assert_eq!(complete("/w/data", &[&data]).as_deref(), Some("/w/data/"));
        assert_eq!(complete("/w/notes.txt", &[&notes]), None);
    }

    #[test]
    fn the_breadcrumb_stops_at_the_top() {
        let names = |parts: Vec<(String, String)>| -> Vec<String> {
            parts.into_iter().map(|(n, p)| format!("{n}={p}")).collect()
        };
        assert_eq!(names(crumbs("/a/b", None)), ["/=/", "a=/a", "b=/a/b"]);
        assert_eq!(names(crumbs("/", None)), ["/=/"]);
        assert_eq!(
            names(crumbs("/a/b/c", Some("/a"))),
            ["a=/a", "b=/a/b", "c=/a/b/c"]
        );
        assert_eq!(names(crumbs("/a", Some("/a/"))), ["a=/a"]);
    }

    #[test]
    fn places_are_most_recent_first_and_limited() {
        let mut places = Places::new();
        for i in 0..12 {
            note_place(&mut places, PlaceKind::Path, &format!("/p{i}"));
        }
        note_place(&mut places, PlaceKind::Path, "/p5");
        let list = &places[&PlaceKind::Path];
        assert_eq!(list.len(), MOST_PLACES);
        assert_eq!(list[0], "/p5");
        assert_eq!(list.iter().filter(|p| *p == "/p5").count(), 1);
        assert!(!places.contains_key(&PlaceKind::Root));
    }
}
