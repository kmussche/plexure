//! Scopes in the UI: the tree of the session, the scope the inputs show, and
//! the tabs below a scope.
//!
//! The scopes are the session's (see "Scopes" in the specification): every UI of
//! it sees the same ones, in [`plexure_core::Snapshot::scopes`], and what is done
//! to them is told the session with actions ([`UiAction::CreateScope`] and the
//! like), so that nothing of them is kept here but which one the inputs show
//! ([`Scopes::selected`], kept with the file) and the one just asked for.
//!
//! A tab with a result is a leaf scope, a context of the session below a scope
//! ([`crate::tab_values`]): below the selected one, which it follows, or below
//! the one the user pinned it to ("Move to scope…" in its menu moves it). The
//! outputs open and close the following tabs, the Tabs section lists the pinned
//! ones.
//!
//! A scope is addressed as the session has the client name it: the main scope
//! (`Default` unless the user changed that) is [`ROOT_CONTEXT`], as it is of
//! everything which says "the inputs"; any other by the id of its context.

use crate::PlexureApp;
use crate::dock::Tab;
use crate::icons;
use crate::value_view::Target;
use egui::containers::menu::SubMenuButton;
use egui::{RichText, Ui};
use plexure_core::{ContextId, NodeId, ParamKey, ROOT_CONTEXT, ScopeSnapshot, UiAction};
use serde::{Deserialize, Serialize};

pub(crate) use plexure_core::ScopeId;

/// How long a scope the user just made is waited for, in seconds, to be shown
/// when it is there.
const AWAIT_SECONDS: f64 = 10.0;

/// What the UI keeps of scopes, which the session owns.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Scopes {
    /// The scope the inputs show, outputs and new tabs are of; `None` is the
    /// main scope. One which is not there (any more) is that as well.
    pub selected: Option<ScopeId>,
    /// A scope just asked for, by its parent and name, and until when (in
    /// seconds of the clock of the UI): the inputs show it once it is there.
    #[serde(skip)]
    pub awaited: Option<(Option<ScopeId>, String, f64)>,
}

/// The colour of a scope's tabs: a hue from its id, spread around the colour
/// circle by the golden angle, so that it is stable and scopes next to each
/// other differ.
pub(crate) fn color(id: ScopeId) -> egui::Color32 {
    let hue = (f64::from(id) * 0.618_033_988_75).fract() as f32;
    egui::ecolor::Hsva::new(hue, 0.55, 0.85, 1.0).into()
}

/// How a scope is addressed in actions: the main scope is the root.
pub(crate) fn address(scope: &ScopeSnapshot) -> ContextId {
    match scope.main {
        true => ROOT_CONTEXT,
        false => scope.context,
    }
}

/// Where the value of a parameter in a scope comes from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Source {
    /// The scope sets it.
    Here,
    /// A scope above it does, with this path.
    Above(String),
    /// None does: the default of the parameter, or what its node returned.
    Default,
}

impl PlexureApp {
    /// The scopes there are, each after its parent, with how deep they are.
    pub(crate) fn scope_tree(&self) -> Vec<(&ScopeSnapshot, usize)> {
        let depth = |s: &ScopeSnapshot| s.path.matches('/').count();
        self.snapshot.scopes.iter().map(|s| (s, depth(s))).collect()
    }

    pub(crate) fn scope(&self, id: ScopeId) -> Option<&ScopeSnapshot> {
        self.snapshot.scopes.iter().find(|s| s.id == id)
    }

    /// The scope the session computes everything not on demand in.
    pub(crate) fn main_scope(&self) -> Option<&ScopeSnapshot> {
        self.snapshot.scopes.iter().find(|s| s.main)
    }

    /// The scope the inputs show: the one chosen, else the main one, else the
    /// first (the user may have deleted the main one).
    pub(crate) fn selected_scope(&self) -> Option<&ScopeSnapshot> {
        let chosen = self.scopes.selected.and_then(|id| self.scope(id));
        chosen
            .or_else(|| self.main_scope())
            .or_else(|| self.snapshot.scopes.first())
    }

    /// The name of a scope, as the tabs say it.
    pub(crate) fn scope_name(&self, id: Option<ScopeId>) -> String {
        match id.and_then(|id| self.scope(id)) {
            Some(scope) => scope.name.clone(),
            None => "?".to_owned(),
        }
    }

    /// The titles of the jobs which use scope `id`: those with it, and those
    /// with none while it is the main scope.
    pub(crate) fn jobs_in(&self, id: ScopeId) -> Vec<String> {
        let main = self.main_scope().map(|s| s.id);
        let uses = |s: &&plexure_core::JobStatus| s.job.scope.or(main) == Some(id);
        let jobs = self.snapshot.jobs.iter().filter(uses);
        jobs.map(|s| s.job.title()).collect()
    }

    /// Whether there are several scopes, so that tabs say theirs.
    pub(crate) fn several_scopes(&self) -> bool {
        self.snapshot.scopes.len() > 1
    }

    /// The context the inputs and outputs show, `None` for the main scope
    /// (which the fields of the snapshot are).
    pub(crate) fn panel_context(&self) -> Option<ContextId> {
        self.selected_scope().filter(|s| !s.main).map(|s| s.context)
    }

    /// What actions of the inputs and outputs name as their context.
    pub(crate) fn panel_address(&self) -> ContextId {
        self.selected_scope().map_or(ROOT_CONTEXT, address)
    }

    /// The context what a plot in a tab of `scope` sets is of: the scope, so
    /// that it acts on more than the one tab.
    pub(crate) fn setter_context(&self, scope: Option<ScopeId>) -> ContextId {
        let scope = scope.and_then(|id| self.scope(id));
        scope.map_or(ROOT_CONTEXT, address)
    }

    /// The scope which `context` is, or is below: a context of a tab is below
    /// its scope. `None` is the main scope, which the fields of the snapshot
    /// are, and the root of the tabs.
    pub(crate) fn scope_at(&self, context: Option<ContextId>) -> Option<&ScopeSnapshot> {
        let mut at = context.filter(|&c| c != ROOT_CONTEXT);
        // Not forever, if the session were to say a context is its own parent.
        for _ in 0..=self.snapshot.contexts.len() {
            let Some(id) = at else {
                return self.main_scope();
            };
            if let Some(scope) = self.snapshot.scopes.iter().find(|s| s.context == id) {
                return Some(scope);
            }
            at = (self.snapshot.contexts.iter().find(|c| c.id == id))
                .map(|c| c.parent)
                .filter(|&p| p != ROOT_CONTEXT);
        }
        None
    }

    /// The scope which turned debug display on for the node `name` in what
    /// `scope` is or is below: the closest one, which is `scope` itself if it
    /// did, else one above it.
    pub(crate) fn debug_from<'a>(
        &'a self,
        scope: &'a ScopeSnapshot,
        name: &str,
    ) -> Option<&'a ScopeSnapshot> {
        let mut at = Some(scope);
        for _ in 0..=self.snapshot.scopes.len() {
            let here = at?;
            if here.debug.contains(name) {
                return Some(here);
            }
            at = here.parent.and_then(|id| self.scope(id));
        }
        None
    }

    /// Whether the node `name` keeps what it displays in `context` (see
    /// [`Self::scope_at`]): debug display is on for it in the scope or above.
    pub(crate) fn debugged_in(&self, context: Option<ContextId>, name: &str) -> bool {
        let scope = self.scope_at(context);
        scope.is_some_and(|scope| self.debug_from(scope, name).is_some())
    }

    /// What the nodes with debug display have displayed in a context of the
    /// app (or a scope), `None` for the main scope.
    pub(crate) fn displays_in(
        &self,
        context: Option<ContextId>,
    ) -> &std::collections::BTreeMap<NodeId, plexure_core::Display> {
        let tab = context.and_then(|c| self.snapshot.contexts.iter().find(|s| s.id == c));
        let scope = context.and_then(|c| self.snapshot.scopes.iter().find(|s| s.context == c));
        match (tab, scope) {
            (Some(found), _) => &found.displays,
            (None, Some(found)) => &found.displays,
            (None, None) => &self.snapshot.displays,
        }
    }

    /// Turns debug display on or off for the node `name` in the scope shown,
    /// which holds below it too. Where it is on in a scope above, it is turned
    /// off there.
    pub(crate) fn set_debug(&mut self, ctx: &egui::Context, name: &str, on: bool) {
        let Some(scope) = self.selected_scope().map(|s| s.id) else {
            return;
        };
        let action = UiAction::SetDebug {
            scope,
            node: name.to_owned(),
            on,
        };
        self.send_scope_action(ctx, action);
    }

    /// Shows scope `id` in the inputs.
    pub(crate) fn select_scope(&mut self, id: ScopeId) {
        if self.selected_scope().map(|s| s.id) != Some(id) {
            // What was being typed was for the other.
            self.drafts.clear();
        }
        self.scopes.selected = Some(id);
    }

    /// Where the value of parameter `key` in scope `scope` comes from.
    pub(crate) fn source_of(&self, scope: &ScopeSnapshot, key: ParamKey) -> Source {
        let mut at = Some(scope);
        // Not forever, if the session were to say a scope is its own parent.
        for _ in 0..=self.snapshot.scopes.len() {
            let Some(here) = at else {
                break;
            };
            if here.values.iter().any(|(k, _)| *k == key) {
                return match here.id == scope.id {
                    true => Source::Here,
                    false => Source::Above(here.path.clone()),
                };
            }
            at = here.parent.and_then(|id| self.scope(id));
        }
        Source::Default
    }

    /// Shows a scope which was asked for as soon as it is there.
    pub(crate) fn show_awaited_scope(&mut self, now: f64) {
        let Some((parent, name, until)) = self.scopes.awaited.clone() else {
            return;
        };
        let found = self
            .snapshot
            .scopes
            .iter()
            .find(|s| s.parent == parent && s.name == name)
            .map(|s| s.id);
        match found {
            Some(id) => {
                self.select_scope(id);
                self.scopes.awaited = None;
            }
            None if now > until => self.scopes.awaited = None,
            None => {}
        }
    }

    /// Sends an action about scopes.
    fn send_scope_action(&mut self, ctx: &egui::Context, action: UiAction) {
        if self.offline {
            return;
        }
        if let Some(backend) = &mut self.backend {
            backend.send(ctx, action);
        }
        ctx.request_repaint();
    }

    /// Asks the session for a scope named `name` below `parent`, to be shown.
    fn create_scope(&mut self, ctx: &egui::Context, parent: Option<ScopeId>, name: String) {
        let until = ctx.input(|i| i.time) + AWAIT_SECONDS;
        self.scopes.awaited = Some((parent, name.clone(), until));
        self.send_scope_action(ctx, UiAction::CreateScope { parent, name });
    }

    /// Asks the session to delete a scope; what was below it moves up, and the
    /// inputs show the scope above it.
    fn delete_scope(&mut self, ctx: &egui::Context, id: ScopeId) {
        let parent = self.scope(id).and_then(|s| s.parent);
        if self.scopes.selected == Some(id) || self.selected_scope().map(|s| s.id) == Some(id) {
            self.scopes.selected = parent;
        }
        self.send_scope_action(ctx, UiAction::DeleteScope { id });
    }

    /// Whether a scope can be named `name` below `parent`, except `except`: why
    /// not, if it cannot.
    fn name_problem(
        &self,
        parent: Option<ScopeId>,
        name: &str,
        except: Option<ScopeId>,
    ) -> Option<String> {
        if name.trim().is_empty() {
            return Some("A scope has a name".to_owned());
        }
        if name.contains('/') {
            return Some("A name of a scope has no `/`".to_owned());
        }
        let name = name.trim();
        let taken = self
            .snapshot
            .scopes
            .iter()
            .any(|s| s.parent == parent && s.name == name && Some(s.id) != except);
        taken.then(|| format!("There is a scope {name} already"))
    }

    /// A name for a new scope below `parent` which none of its children has,
    /// `scope N`.
    fn free_name(&self, parent: Option<ScopeId>) -> String {
        let mut n = self.snapshot.scopes.len() + 1;
        while self
            .name_problem(parent, &format!("scope {n}"), None)
            .is_some()
        {
            n += 1;
        }
        format!("scope {n}")
    }

    /// Pins a tab to a scope (and so makes the session move its context).
    pub(crate) fn move_tab_to(&mut self, tab: &Tab, scope: ScopeId) {
        if let Some(fixed) = self.fixed_mut(tab) {
            fixed.scope = Some(scope);
        }
    }

    /// The views of what `tab` shows: the instance of each, whether it is open
    /// and the scope it is pinned to.
    pub(crate) fn views_of(&self, tab: &Tab) -> Vec<(u32, bool, Option<ScopeId>)> {
        match tab {
            Tab::Table(target) => (self.tables.iter())
                .filter(|(t, _)| same_result(t, target))
                .map(|(t, v)| (t.instance, v.open, v.fixed.scope))
                .collect(),
            Tab::Image(target) => (self.images.iter())
                .filter(|(t, _)| same_result(t, target))
                .map(|(t, v)| (t.instance, v.open, v.fixed.scope))
                .collect(),
            Tab::Value((node, _)) => (self.trees.iter())
                .filter(|((n, _), _)| n == node)
                .map(|((_, i), v)| (*i, v.open, v.fixed.scope))
                .collect(),
            _ => Vec::new(),
        }
    }

    /// The tab of what `tab` shows which follows the selected scope: the one
    /// which is open, else a closed one, else a new one.
    pub(crate) fn following_tab(&self, tab: Tab) -> Tab {
        let instance = instance_for(&self.views_of(&tab), None, 0);
        match tab {
            Tab::Table(target) => Tab::Table(Target { instance, ..target }),
            Tab::Image(target) => Tab::Image(Target { instance, ..target }),
            Tab::Value((node, _)) => Tab::Value((node, instance)),
            other => other,
        }
    }
}

/// Whether two targets show the same thing, whichever their instance.
pub(crate) fn same_result(a: &Target, b: &Target) -> bool {
    (&a.node, &a.path, &a.label, a.stored) == (&b.node, &b.path, &b.label, b.stored)
}

/// The instance of the tab to show a thing in, pinned to `pin` or following:
/// of its `views` (see [`PlexureApp::views_of`]) the open one which is pinned
/// so, `preferred` if it is, else `preferred` or another which is closed, else
/// a new one.
pub(crate) fn instance_for(
    views: &[(u32, bool, Option<ScopeId>)],
    pin: Option<ScopeId>,
    preferred: u32,
) -> u32 {
    let open_so = |v: &&(u32, bool, Option<ScopeId>)| v.1 && v.2 == pin;
    let at = |v: &&(u32, bool, Option<ScopeId>)| v.0 == preferred;
    if views.iter().filter(open_so).any(|v| at(&v)) {
        return preferred;
    }
    if let Some(found) = views.iter().filter(open_so).map(|v| v.0).min() {
        return found;
    }
    if !views.iter().any(|v| v.0 == preferred && v.1) {
        return preferred;
    }
    let closed = views.iter().filter(|v| !v.1).map(|v| v.0).min();
    closed.unwrap_or_else(|| views.iter().map(|v| v.0).max().map_or(0, |i| i + 1))
}

/// What is dragged onto a scope of the tree: a scope of it, or a tab of the
/// Tabs section.
#[derive(Clone, Debug)]
enum Drag {
    Scope(ScopeId),
    Tab(Tab),
}

/// A name being entered in the tree.
#[derive(Clone, Debug)]
enum Editing {
    /// A new scope below `parent` (`None`: at the top).
    New {
        parent: Option<ScopeId>,
        name: String,
        /// Whether the field is yet to take the focus.
        focus: bool,
    },
    /// The new name of a scope.
    Rename {
        id: ScopeId,
        name: String,
        focus: bool,
    },
}

fn editing_id() -> egui::Id {
    egui::Id::unique("scope name being entered")
}

fn editing(ui: &Ui) -> Option<Editing> {
    ui.data(|d| d.get_temp(editing_id()))
}

fn set_editing(ui: &Ui, editing: Option<Editing>) {
    ui.data_mut(|d| match editing {
        Some(editing) => {
            d.insert_temp(editing_id(), editing);
        }
        None => d.remove::<Editing>(editing_id()),
    });
}

/// Starts asking for the name of a scope below the one the inputs show; the
/// tree shows the field.
pub(crate) fn begin_new_scope(app: &mut PlexureApp, ui: &Ui) {
    let parent = app.selected_scope().map(|s| s.id);
    app.sections.scopes = true;
    let name = String::new();
    set_editing(
        ui,
        Some(Editing::New {
            parent,
            name,
            focus: true,
        }),
    );
}

/// The ids of the scopes below `parent`, by name.
fn children_of(app: &PlexureApp, parent: Option<ScopeId>) -> Vec<ScopeId> {
    let mut children: Vec<&ScopeSnapshot> = (app.snapshot.scopes.iter())
        .filter(|s| s.parent == parent)
        .collect();
    children.sort_by(|a, b| a.name.cmp(&b.name));
    children.into_iter().map(|s| s.id).collect()
}

/// Whether scope `id` may be moved below `parent` (`None`: to the top).
fn can_move(app: &PlexureApp, id: ScopeId, parent: Option<ScopeId>) -> bool {
    let Some(scope) = app.scope(id) else {
        return false;
    };
    let inside = |p: &ScopeSnapshot| p.id == id || p.path.starts_with(&format!("{}/", scope.path));
    let under = parent.and_then(|p| app.scope(p)).is_some_and(inside);
    !under && scope.parent != parent && app.name_problem(parent, &scope.name, Some(id)).is_none()
}

/// The title of the Scopes section: it says which scope is selected, so that
/// it is seen while the section is closed.
pub(crate) fn section_title(app: &PlexureApp) -> String {
    match app.selected_scope() {
        Some(scope) => format!("Scopes · {}", scope.path),
        None => "Scopes".to_owned(),
    }
}

/// The body of the Scopes section: the whole tree of scopes, and a button for a
/// new one at the top.
pub(crate) fn tree(app: &mut PlexureApp, ui: &mut Ui) {
    if app.snapshot.scopes.is_empty() {
        ui.weak("No scopes");
    }
    for id in children_of(app, None) {
        scope_rows(app, ui, id, 0);
    }
    if let Some(Editing::New { parent: None, .. }) = editing(ui) {
        name_row(app, ui, 0);
    }
    let new = ui.add(egui::Button::new("+ New scope").small());
    new.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "new top-level scope"));
    let hint = "A scope at the top: it takes the values from the defaults until you set some";
    if new.on_hover_text(hint).clicked() {
        let name = String::new();
        set_editing(
            ui,
            Some(Editing::New {
                parent: None,
                name,
                focus: true,
            }),
        );
    }
    // Dragging is over: nothing is left to be dropped on.
    if !egui::DragAndDrop::has_any_payload(ui.ctx()) {
        return;
    }
    ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
}

const INDENT: f32 = 14.0;

/// The row of a scope, then those of the scopes below it.
fn scope_rows(app: &mut PlexureApp, ui: &mut Ui, id: ScopeId, depth: usize) {
    let Some(scope) = app.scope(id) else {
        return;
    };
    let (name, path, main) = (scope.name.clone(), scope.path.clone(), scope.main);
    let selected = app.selected_scope().map(|s| s.id) == Some(id);
    let renaming = matches!(editing(ui), Some(Editing::Rename { id: r, .. }) if r == id);
    ui.horizontal(|ui| {
        ui.add_space(INDENT * depth as f32);
        let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, color(id));
        if renaming {
            rename_field(app, ui, id);
            return;
        }
        let text = match selected {
            true => RichText::new(&name).strong(),
            false => RichText::new(&name),
        };
        let button = egui::Button::selectable(selected, text).sense(egui::Sense::click_and_drag());
        let row = ui.add(button);
        row.widget_info(|| {
            let what = format!("go to {name}");
            egui::WidgetInfo::selected(egui::Role::Button, true, selected, what)
        });
        let hint = if main {
            format!("{path}: the scope which computes everything not on demand")
        } else {
            path.clone()
        };
        let row = row.on_hover_text(format!(
            "{hint}\nClick to show its values; drag it onto another scope to move it"
        ));
        if row.clicked() {
            app.select_scope(id);
            ui.ctx().request_repaint();
        }
        row.dnd_set_drag_payload(Drag::Scope(id));
        drop_on(app, ui, &row, id);
        row.context_menu(|ui| scope_menu(app, ui, id));
    });
    for child in children_of(app, Some(id)) {
        scope_rows(app, ui, child, depth + 1);
    }
    if let Some(Editing::New {
        parent: Some(parent),
        ..
    }) = editing(ui)
        && parent == id
    {
        name_row(app, ui, depth + 1);
    }
}

/// What dropping what is dragged on the row of scope `id` does; the row
/// marks itself while it would.
fn drop_on(app: &mut PlexureApp, ui: &Ui, row: &egui::Response, id: ScopeId) {
    let allowed = |drag: &Drag, app: &PlexureApp| match drag {
        Drag::Scope(moved) => can_move(app, *moved, Some(id)),
        Drag::Tab(tab) => app.fixed(tab).is_some_and(|f| f.scope != Some(id)),
    };
    if let Some(drag) = row.dnd_hover_payload::<Drag>()
        && allowed(&drag, app)
    {
        ui.painter().rect_stroke(
            row.rect.expand(1.0),
            2.0,
            egui::Stroke::new(1.5, ui.visuals().selection.bg_fill),
            egui::StrokeKind::Outside,
        );
    }
    if let Some(drag) = row.dnd_release_payload::<Drag>()
        && allowed(&drag, app)
    {
        match &*drag {
            Drag::Scope(moved) => {
                let action = UiAction::MoveScope {
                    id: *moved,
                    parent: Some(id),
                };
                app.send_scope_action(ui.ctx(), action);
            }
            Drag::Tab(tab) => app.move_tab_to(tab, id),
        }
        ui.ctx().request_repaint();
    }
}

/// The pinned result tabs of this UI with their scope, in the order of the scopes
/// tree, by title within a scope.
fn result_tabs(app: &PlexureApp) -> Vec<(Tab, ScopeId, String)> {
    let tables = (app.tables.iter())
        .filter(|(_, view)| view.open)
        .map(|(target, view)| (Tab::Table(target.clone()), view.fixed.scope));
    let images = (app.images.iter())
        .filter(|(_, view)| view.open)
        .map(|(target, view)| (Tab::Image(target.clone()), view.fixed.scope));
    let trees = (app.trees.iter())
        .filter(|(_, view)| view.open)
        .map(|(key, view)| (Tab::Value(key.clone()), view.fixed.scope));
    let mut tabs: Vec<(Tab, ScopeId, String)> = tables
        .chain(images)
        .chain(trees)
        .filter_map(|(tab, scope)| {
            let title = crate::tab_values::short_title(app, &tab)?;
            Some((tab, scope?, title))
        })
        .collect();
    let path = |id| app.scope(id).map(|s| s.path.as_str());
    tabs.sort_by(|a, b| (path(a.1), &a.2).cmp(&(path(b.1), &b.2)));
    tabs
}

/// The body of the Tabs section: a row per pinned result tab.
pub(crate) fn tabs(app: &mut PlexureApp, ui: &mut Ui) {
    let tabs = result_tabs(app);
    if tabs.is_empty() {
        ui.weak("No pinned tabs").on_hover_text("Pin a result tab to keep it in a scope");
    }
    for (tab, scope, title) in tabs {
        tab_row(app, ui, &tab, scope, &title);
    }
}

/// The row of a tab: a click brings it to the front, a drag onto a scope of the
/// tree moves it.
fn tab_row(app: &mut PlexureApp, ui: &mut Ui, tab: &Tab, scope: ScopeId, title: &str) {
    let front = app.docking.was_in_front(tab);
    let path = app.scope(scope).map(|s| s.path.clone()).unwrap_or_default();
    ui.horizontal(|ui| {
        let (rect, _) = ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
        ui.painter().circle_filled(rect.center(), 4.0, color(scope));
        let text = match front {
            true => RichText::new(title).strong(),
            false => RichText::new(title),
        };
        let button = egui::Button::selectable(false, text).sense(egui::Sense::click_and_drag());
        let row = ui.add(button);
        row.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, format!("go to tab {title}"))
        });
        let row = row.on_hover_text(format!(
            "{path}\nClick to bring the tab to the front; drag it onto a scope to show it \
             with the values of that scope"
        ));
        if row.clicked() {
            app.focusing = Some(tab.clone());
            ui.ctx().request_repaint();
        }
        row.dnd_set_drag_payload(Drag::Tab(tab.clone()));
        row.context_menu(|ui| {
            move_tab_entry(app, ui, tab);
            let close = ui.button("Close");
            close.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "close tab"));
            if close.clicked() {
                app.close(tab);
                ui.close();
                ui.ctx().request_repaint();
            }
        });
    });
}

/// A submenu "Move to…" listing the scopes `allowed` says, indented as the tree
/// is, and "Top level" if `top` is `Some(allowed)`; `done` gets the choice.
fn move_menu(
    app: &mut PlexureApp,
    ui: &mut Ui,
    label: &str,
    allowed: impl Fn(&PlexureApp, &ScopeSnapshot) -> bool,
    top: Option<bool>,
    done: impl FnOnce(&mut PlexureApp, Option<ScopeId>),
) {
    let button = egui::Button::new(format!("{} Move to…", icons::FORWARD))
        .right_text(SubMenuButton::arrow_atom(None));
    let (response, inner) = SubMenuButton::from_button(button).ui(ui, |ui| {
        let mut chosen = None;
        if let Some(enabled) = top {
            let entry = ui.add_enabled(enabled, egui::Button::new("Top level"));
            entry.widget_info(|| {
                egui::WidgetInfo::labeled(
                    egui::Role::Button,
                    enabled,
                    format!("{label} to the top"),
                )
            });
            if entry.clicked() {
                chosen = Some(None);
                ui.close();
            }
        }
        for (scope, depth) in app.scope_tree() {
            let enabled = allowed(app, scope);
            let path = scope.path.clone();
            ui.horizontal(|ui| {
                ui.add_space(INDENT * depth as f32);
                let entry = ui.add_enabled(enabled, egui::Button::new(&scope.name));
                entry.widget_info(|| {
                    let what = format!("{label} to {path}");
                    egui::WidgetInfo::labeled(egui::Role::Button, enabled, what)
                });
                if entry.clicked() {
                    chosen = Some(Some(scope.id));
                    ui.close();
                }
            });
        }
        chosen
    });
    response.on_hover_text("Move it below another scope");
    if let Some(Some(chosen)) = inner.map(|i| i.inner) {
        done(app, chosen);
        ui.close();
    }
}

/// The context menu of a scope.
fn scope_menu(app: &mut PlexureApp, ui: &mut Ui, id: ScopeId) {
    let Some(scope) = app.scope(id) else {
        return;
    };
    let name = scope.name.clone();
    let new = ui.button("New scope below");
    new.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "new scope below"));
    if new.clicked() {
        let parent = Some(id);
        set_editing(
            ui,
            Some(Editing::New {
                parent,
                name: String::new(),
                focus: true,
            }),
        );
        ui.close();
    }
    let rename = ui.button("Rename");
    rename.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, "rename scope"));
    if rename.clicked() {
        set_editing(
            ui,
            Some(Editing::Rename {
                id,
                name,
                focus: true,
            }),
        );
        ui.close();
    }
    let current = app.scope(id).and_then(|s| s.parent);
    let top = current.is_some() && can_move(app, id, None);
    let ctx = ui.ctx().clone();
    move_menu(
        app,
        ui,
        "move scope",
        |app, s| can_move(app, id, Some(s.id)),
        Some(top),
        |app, parent| {
            let action = UiAction::MoveScope { id, parent };
            app.send_scope_action(&ctx, action);
        },
    );
    let used = app.jobs_in(id);
    let button = egui::Button::new(format!("{} Delete scope", icons::CLEAR));
    let delete = ui.add_enabled(used.is_empty(), button);
    delete.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, used.is_empty(), "delete scope")
    });
    let hint = if used.is_empty() {
        "Delete this scope: the scopes below it, and tabs opened from it, \
         move to the scope above it"
            .to_owned()
    } else {
        format!(
            "Jobs use this scope: {}. Delete them or give them another scope first",
            used.join(", ")
        )
    };
    if delete.on_hover_text(hint).clicked() {
        app.delete_scope(ui.ctx(), id);
        ui.close();
    }
}

/// The field with the new name of scope `id`, which renames it on Enter and is
/// left alone on Escape.
fn rename_field(app: &mut PlexureApp, ui: &mut Ui, id: ScopeId) {
    let Some(Editing::Rename {
        mut name,
        mut focus,
        ..
    }) = editing(ui)
    else {
        return;
    };
    let parent = app.scope(id).and_then(|s| s.parent);
    let old = app.scope(id).map(|s| s.name.clone()).unwrap_or_default();
    let field = ui.add(egui::TextEdit::singleline(&mut name).desired_width(140.0));
    field.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, "name of scope"));
    if std::mem::take(&mut focus) {
        field.request_focus();
    }
    let changed = name != old;
    let problem = changed
        .then(|| app.name_problem(parent, &name, Some(id)))
        .flatten();
    let (enter, escape) = ui.input(|i| {
        (
            i.key_pressed(egui::Key::Enter),
            i.key_pressed(egui::Key::Escape),
        )
    });
    let left = field.lost_focus();
    if left && !escape && problem.is_none() {
        set_editing(ui, None);
        if changed {
            let name = name.trim().to_owned();
            app.send_scope_action(ui.ctx(), UiAction::RenameScope { id, name });
        }
        return;
    }
    if escape || (left && problem.is_some() && !enter) {
        set_editing(ui, None);
        return;
    }
    if let Some(problem) = &problem {
        ui.weak(problem);
    }
    set_editing(ui, Some(Editing::Rename { id, name, focus }));
}

/// The row asking for the name of a new scope, with "Create" and "Cancel".
fn name_row(app: &mut PlexureApp, ui: &mut Ui, depth: usize) {
    let Some(Editing::New {
        parent,
        mut name,
        mut focus,
    }) = editing(ui)
    else {
        return;
    };
    let free = app.free_name(parent);
    let mut cancel = false;
    let mut create = false;
    ui.horizontal_wrapped(|ui| {
        ui.add_space(INDENT * depth as f32);
        let edit = egui::TextEdit::singleline(&mut name)
            .hint_text(&free)
            .desired_width(120.0);
        let field = ui.add(edit);
        field.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::TextInput, true, "name of new scope")
        });
        if std::mem::take(&mut focus) {
            field.request_focus();
        }
        if field.lost_focus() {
            let (enter, escape) = ui.input(|i| {
                (
                    i.key_pressed(egui::Key::Enter),
                    i.key_pressed(egui::Key::Escape),
                )
            });
            create = enter;
            cancel = escape;
        }
        let chosen = match name.trim() {
            "" => free.clone(),
            name => name.to_owned(),
        };
        let problem = app.name_problem(parent, &chosen, None);
        let ok = problem.is_none();
        let button = ui.add_enabled(ok, egui::Button::new("Create").small());
        button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, ok, "create scope"));
        let button = button.on_disabled_hover_text(problem.clone().unwrap_or_default());
        create |= button.clicked();
        let button = ui.add(egui::Button::new("Cancel").small());
        button.widget_info(|| {
            egui::WidgetInfo::labeled(egui::Role::Button, true, "cancel new scope")
        });
        cancel |= button.clicked();
        if let Some(problem) = &problem {
            ui.weak(problem);
        }
    });
    let chosen = match name.trim() {
        "" => free,
        name => name.to_owned(),
    };
    if cancel || (create && app.name_problem(parent, &chosen, None).is_none()) {
        set_editing(ui, None);
        if !cancel {
            app.create_scope(ui.ctx(), parent, chosen);
        }
        return;
    }
    // Enter with a name taken: on with the name.
    focus |= create;
    set_editing(
        ui,
        Some(Editing::New {
            parent,
            name,
            focus,
        }),
    );
}

/// In the menu of a result tab: a submenu to move it to another scope.
pub(crate) fn move_tab_entry(app: &mut PlexureApp, ui: &mut Ui, tab: &Tab) {
    let Some(here) = app.fixed(tab).map(|f| f.scope) else {
        return;
    };
    let entry = match here {
        Some(_) => "Move to scope…",
        None => "Pin to scope…",
    };
    let button = egui::Button::new(format!("{} {entry}", icons::FORWARD))
        .right_text(SubMenuButton::arrow_atom(None));
    let (response, inner) = SubMenuButton::from_button(button).ui(ui, |ui| {
        let mut chosen = None;
        for (scope, depth) in app.scope_tree() {
            let on = Some(scope.id) == here;
            let path = scope.path.clone();
            ui.horizontal(|ui| {
                ui.add_space(12.0 * depth as f32);
                let entry = ui.selectable_label(on, &scope.name);
                entry.widget_info(|| {
                    let what = format!("move tab to {path}");
                    egui::WidgetInfo::selected(egui::Role::Button, true, on, what)
                });
                if entry.clicked() {
                    chosen = Some(scope.id);
                    ui.close();
                }
            });
        }
        chosen
    });
    response.on_hover_text("Show this tab with the values of another scope");
    if let Some(Some(scope)) = inner.map(|i| i.inner) {
        app.move_tab_to(tab, scope);
        ui.close();
    }
}
