//! Tabs as leaves of the tree of scopes. A table, image, plot or value tab
//! shows its node from a context of the session ("Contexts" in the
//! specification) below a scope ([`crate::scopes`]), which sets nothing of its
//! own. A tab **follows** the selected scope, until the user **pins** it to one
//! ("📌 Pin"). "📌 Pin values" has the session make a scope below the tab's,
//! which sets the values the node has there, and pins the tab to it; the
//! session deletes it once no tab of a UI is pinned to it any more
//! ([`UiAction::UseScopes`]). Tabs are told apart by [`Target::instance`], so
//! that one node can be open in several, each in another scope.
//!
//! The app works out which contexts it needs from the open tabs every frame
//! ([`PlexureApp::sync_contexts`]) and tells the session what differs from what it
//! told before, so that closing a tab, moving it to another scope, a reload, a
//! restart or a new connection need nothing of their own. A tab of a node which
//! browsers compute, in the main scope, is shown from the main scope itself,
//! where the browser computes it.
//!
//! What the user does in a pinned tab acts in its scope: Recompute, Confirm,
//! Resume, selecting a row, editing metadata. In a following tab it acts in the
//! selected scope ([`PlexureApp::acting_context`]).

use crate::dock::Tab;
use crate::scopes::{ScopeId, address};
use crate::highlight::Selection;
use crate::value_view::{Target, split_key};
use crate::{PlexureApp, Request, icons};
use egui::{Context, Ui};
use plexure_core::{
    ContextId, Graph, NodeAnnotations, NodeId, NodeState, Param, ParamKey, ROOT_CONTEXT,
    RunContext, ScopeSnapshot, Selected, Snapshot, UiAction, ViewKind,
};
use plexure_core::journal::{Note, upstream_parameters};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// What a tab shows of a node whose context the session has not made yet.
static PENDING: NodeState = NodeState::Pending;

/// Seconds a scope asked for is waited for.
const AWAIT_SECONDS: f64 = 10.0;

/// The scope a tab is pinned to, and its title.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Fixed {
    /// The scope the tab is pinned to. `None` while it follows the selected
    /// one.
    pub scope: Option<ScopeId>,
    /// A title the user gave the tab instead of the name of the node; the
    /// mark of the scope stays.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The app's id of the context of the tab, given while it is open (but of
    /// a tab shown from the main scope itself).
    #[serde(skip)]
    pub(crate) id: Option<ContextId>,
}

impl Fixed {
    /// The context of the app the tab is shown from; `None` is the main scope.
    pub fn context(&self) -> Option<ContextId> {
        self.id
    }

    pub fn at(scope: Option<ScopeId>) -> Self {
        Self {
            scope,
            ..Self::default()
        }
    }

    pub fn pinned(&self) -> bool {
        self.scope.is_some()
    }

    /// What closing the tab does: its pin and title go with it, so that a tab
    /// opened again follows the selected scope.
    pub fn close(&mut self) {
        self.scope = None;
        self.title = None;
        self.id = None;
    }
}

/// What is done with a scope asked for once it is there.
#[derive(Clone, Copy, Debug)]
enum Then {
    /// Pins the tab to it.
    Pin,
    /// Opens a copy of the tab pinned to it; whether it is of a figure.
    Copy(bool),
    /// Opens the tab of a note's node pinned to it; whether it is of a figure.
    Open(bool),
    /// Selects it, as the node of a note has no tab.
    Select,
}

/// A scope asked for with [`UiAction::MakeScope`], for a tab to be pinned to
/// it.
#[derive(Debug)]
pub(crate) struct Making {
    request: String,
    /// The tab to pin, or to open a copy of.
    tab: Tab,
    then: Then,
    until: f64,
}

/// A context the app needs.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    parent: ContextId,
    /// What it has in view, by node name.
    demand: BTreeSet<String>,
    /// Of that, what is in a tab in front.
    front: BTreeSet<String>,
}

/// What the session was told of a context.
#[derive(Clone, Debug)]
struct Told {
    parent: ContextId,
    /// What it was told is in view, and of that in front, with the graph
    /// version.
    demand: Option<(u64, BTreeSet<String>, BTreeSet<String>)>,
}

/// The scopes the session was told the tabs are pinned to.
#[derive(Debug)]
struct Held {
    /// The file they are of.
    file: Option<String>,
    /// The graph version they were told with; `None` to tell them again.
    version: Option<u64>,
    scopes: BTreeSet<ScopeId>,
}

/// The contexts of the app, as far as the session is concerned.
#[derive(Debug, Default)]
pub(crate) struct Contexts {
    /// The last id given; ids are not given again.
    last: ContextId,
    told: BTreeMap<ContextId, Told>,
    /// What the session was told is in view in scopes (the one the inputs show),
    /// by their address, with the graph version.
    scope_demand: BTreeMap<ContextId, (u64, BTreeSet<String>)>,
    held: Option<Held>,
    /// The scopes asked for and not there yet.
    making: Vec<Making>,
    /// How many were asked for.
    made: u32,
}

impl Contexts {
    fn allocate(&mut self) -> ContextId {
        self.last += 1;
        self.last
    }

    /// Takes the contexts a snapshot has as what the session was told: after
    /// another file was shown, whose session may have kept contexts of the app,
    /// or another graph, for which it made them again.
    pub fn resync(&mut self, snapshot: &Snapshot) {
        let told = snapshot.contexts.iter().map(|c| {
            let told = Told {
                parent: c.parent,
                demand: None,
            };
            (c.id, told)
        });
        self.told = told.collect();
        self.scope_demand.clear();
        let made = snapshot.contexts.iter().map(|c| c.id).max();
        self.last = self.last.max(made.unwrap_or(ROOT_CONTEXT));
    }

    /// Forgets what the session was told: it may be another one, so it is told
    /// everything again.
    pub fn forget(&mut self) {
        self.told.clear();
        self.scope_demand.clear();
        if let Some(held) = &mut self.held {
            held.version = None;
        }
    }
}

/// The node of a tab, by name: that of a result or of what is inside it, not
/// of stored results or what a node displayed.
pub(crate) fn tab_node(tab: &Tab) -> Option<&str> {
    let key = match tab {
        Tab::Table(target) | Tab::Image(target) if !target.stored => &target.node,
        Tab::Value((key, _)) => key,
        _ => return None,
    };
    let (node, debug) = split_key(key);
    (!debug).then_some(node)
}

/// Whether a tab is about what a node displayed (see [`tab_node`]).
fn is_debug_tab(tab: &Tab) -> bool {
    let key = match tab {
        Tab::Table(target) | Tab::Image(target) if !target.stored => &target.node,
        Tab::Value((key, _)) => key,
        _ => return false,
    };
    split_key(key).1
}

/// What tells tabs of one thing apart.
fn instance(tab: &Tab) -> u32 {
    match tab {
        Tab::Table(target) | Tab::Image(target) => target.instance,
        Tab::Value((_, instance)) => *instance,
        _ => 0,
    }
}

/// How a tab is called in the names of its widgets: by what it shows and, but
/// for the first, its instance.
pub(crate) fn tab_name(tab: &Tab) -> String {
    let label = match tab {
        Tab::Table(target) | Tab::Image(target) => target.label.clone(),
        Tab::Value((key, _)) => key.clone(),
        _ => String::new(),
    };
    match instance(tab) {
        0 => label,
        n => format!("{label} ({})", n + 1),
    }
}

/// The longest title a tab has, in characters.
const TITLE_LENGTH: usize = 40;

/// The icon and the name of what a result tab shows, without what its values
/// add: `("📋", "curves")`.
fn icon_and_name(app: &PlexureApp, tab: &Tab) -> Option<(String, String)> {
    match tab {
        Tab::Table(target) => Some((icons::TABLE.to_owned(), target.label.clone())),
        Tab::Image(target) => {
            let figure = app.images.get(target).is_some_and(|i| i.figure);
            let icon = if figure { icons::PLOT } else { icons::IMAGE };
            Some((icon.to_owned(), target.label.clone()))
        }
        Tab::Value(key) => {
            let title = crate::value_view::title(app, key);
            let (icon, name) = title.split_once(' ')?;
            Some((icon.to_owned(), name.to_owned()))
        }
        _ => None,
    }
}

/// The short title of a table, image or value tab: its icon, its name (or
/// the title the user gave it); of a pinned one ` · scope` while there are
/// several scopes, or ` 📌`; and ` (k)` to tell duplicates apart which
/// neither does. At most [`TITLE_LENGTH`] characters.
pub(crate) fn short_title(app: &PlexureApp, tab: &Tab) -> Option<String> {
    let (icon, name) = icon_and_name(app, tab)?;
    let fixed = app.fixed(tab);
    let name = fixed.and_then(|f| f.title.as_deref()).unwrap_or(&name);
    let scope = fixed.and_then(|f| f.scope).filter(|_| app.several_scopes());
    let scope = scope.map(|s| format!(" · {}", app.scope_name(Some(s))));
    let pinned = fixed.is_some_and(Fixed::pinned);
    let plain = scope.is_none();
    let mut marks = scope.unwrap_or_default();
    if pinned && plain {
        marks = format!(" {}", icons::PIN);
    }
    // A following tab is numbered only next to another one of the same.
    let twin = || {
        app.views_of(tab)
            .iter()
            .any(|&(i, open, scope)| open && scope.is_none() && i != instance(tab))
    };
    if plain && instance(tab) > 0 && (pinned || twin()) {
        marks += &format!(" ({})", instance(tab) + 1);
    }
    Some(cut(&format!("{icon} {name}{marks}"), TITLE_LENGTH))
}

/// `text` of at most `length` characters, cut with "…".
fn cut(text: &str, length: usize) -> String {
    if text.chars().count() <= length {
        return text.to_owned();
    }
    let kept: String = text.chars().take(length - 1).collect();
    format!("{kept}…")
}

/// What the tooltip of a result tab says: the node and what it shows, the
/// scope, the values of one Plexure made and which duplicate it is.
pub(crate) fn details(app: &PlexureApp, tab: &Tab) -> Option<String> {
    let (_, name) = icon_and_name(app, tab)?;
    let kind = match tab {
        Tab::Table(_) => "table",
        Tab::Image(target) if app.images.get(target).is_some_and(|i| i.figure) => "plot",
        Tab::Image(_) => "image",
        _ => "value",
    };
    let mut lines = vec![format!("{name} ({kind})")];
    let fixed = app.fixed(tab);
    if let Some(scope) = fixed.and_then(|f| f.scope).and_then(|s| app.scope(s)) {
        lines.push(format!("Pinned to scope: {}", scope.path));
    } else if app.several_scopes() {
        lines.push("Follows the selected scope".to_owned());
    }
    let made = fixed.and_then(|f| app.made_scope(f.scope?));
    if let Some(scope) = made {
        lines.push(format!("Its values: {}", summary(&app.snapshot.graph, scope, ", ")));
    }
    if instance(tab) > 0 {
        lines.push(format!("Duplicate {} of this result", instance(tab) + 1));
    }
    Some(lines.join("\n"))
}

/// The colour a result tab is tinted with: that of the scope it is pinned to
/// while there are several; none for the others.
pub(crate) fn tint(app: &PlexureApp, tab: &Tab) -> Option<egui::Color32> {
    let scope = app.fixed(tab)?.scope.filter(|_| app.several_scopes())?;
    Some(crate::scopes::color(scope))
}

/// `label=value` for each value a scope sets, joined by `separator`.
fn summary(graph: &Graph, scope: &ScopeSnapshot, separator: &str) -> String {
    let each = (scope.values.iter()).map(|(key, text)| match text {
        Some(text) => format!("{}={text}", graph.parameter_label(*key)),
        None => format!("{} unset", graph.parameter_label(*key)),
    });
    each.collect::<Vec<_>>().join(separator)
}

/// The contexts told below `id`, at any depth.
fn below(told: &BTreeMap<ContextId, Told>, id: ContextId) -> Vec<ContextId> {
    let mut found = vec![id];
    let mut i = 0;
    while i < found.len() {
        let parent = found[i];
        let children = told.iter().filter(|(_, t)| t.parent == parent);
        found.extend(children.map(|(&child, _)| child));
        i += 1;
    }
    found.remove(0);
    found
}

/// Whether a tab is pinned to a scope which is not there (any more).
fn gone_from(scopes: &[ScopeSnapshot], pinned: Option<ScopeId>) -> bool {
    !scopes.is_empty() && pinned.is_some_and(|s| !scopes.iter().any(|x| x.id == s))
}

/// Ids of contexts, each after its parent; a parent which is none of them (a
/// scope) is the session's.
fn parents_first(wanted: &BTreeMap<ContextId, Wanted>) -> Vec<ContextId> {
    let tops = wanted.iter().filter(|(_, w)| !wanted.contains_key(&w.parent));
    let mut order: Vec<ContextId> = tops.map(|(&id, _)| id).collect();
    let mut i = 0;
    while i < order.len() {
        let parent = order[i];
        let children = wanted.iter().filter(|(_, w)| w.parent == parent);
        order.extend(children.map(|(&id, _)| id));
        i += 1;
    }
    order
}

impl PlexureApp {
    /// What a run was for, in words: the inputs, a scope, a tab, or what an input overriding parameters takes in one of them.
    pub(crate) fn run_context_name(&self, context: RunContext, hidden: bool) -> String {
        let place = match context {
            RunContext::Root => "the parameters".to_owned(),
            RunContext::Other => "another context".to_owned(),
            RunContext::Own(id) => {
                let scope = self.snapshot.scopes.iter().find(|s| s.context == id);
                let of_tab = |fixed: &Fixed| fixed.id == Some(id);
                let tab = (self.tables.iter())
                    .map(|(target, view)| (&target.node, &view.fixed))
                    .chain(self.images.iter().map(|(t, v)| (&t.node, &v.fixed)))
                    .chain(self.trees.iter().map(|(key, v)| (&key.0, &v.fixed)))
                    .find(|(_, fixed)| of_tab(fixed));
                match (scope, tab) {
                    (Some(scope), _) => format!("the scope \"{}\"", scope.name),
                    (None, Some((node, _))) => format!("a tab of `{node}`"),
                    (None, None) => format!("context {id}"),
                }
            }
        };
        match hidden {
            true => format!("an override of {place}"),
            false => place,
        }
    }

    /// The state of node `id` in a context of the app (or of a scope), `None`
    /// for the main scope. A context the session has not made yet is about to
    /// compute.
    pub(crate) fn state_in(&self, id: NodeId, context: Option<ContextId>) -> Option<&NodeState> {
        let Some(context) = context else {
            return self.snapshot.nodes.get(id.0);
        };
        let tab = self.snapshot.contexts.iter().find(|c| c.id == context);
        let scope = self.snapshot.scopes.iter().find(|s| s.context == context);
        match (tab, scope) {
            (Some(found), _) => found.nodes.get(id.0),
            (None, Some(found)) => found.nodes.get(id.0),
            (None, None) => Some(&PENDING),
        }
    }

    /// Why the result of a node in a context of the app is outdated, if a file which
    /// is not watched changed since.
    pub(crate) fn outdated_in(&self, id: NodeId, context: Option<ContextId>) -> Option<String> {
        self.state_in(id, context)?
            .outdated(&self.snapshot.unwatched)
    }

    /// The parameters as a context of the app (or a scope) has them, `None` for
    /// the main scope; those of that until the session made it.
    pub(crate) fn params_in(&self, context: Option<ContextId>) -> &[Param] {
        let tab = context.and_then(|c| self.snapshot.contexts.iter().find(|s| s.id == c));
        let scope = context.and_then(|c| self.snapshot.scopes.iter().find(|s| s.context == c));
        match (tab, scope) {
            (Some(found), _) => &found.params,
            (None, Some(found)) => &found.params,
            (None, None) => &self.snapshot.params,
        }
    }

    /// The rows selected in data frames in a context of the app (or a scope).
    pub(crate) fn selected_in(&self, context: Option<ContextId>) -> &[Selected] {
        let tab = context.and_then(|c| self.snapshot.contexts.iter().find(|s| s.id == c));
        let scope = context.and_then(|c| self.snapshot.scopes.iter().find(|s| s.context == c));
        match (tab, scope) {
            (Some(found), _) => &found.selected,
            (None, Some(found)) => &found.selected,
            (None, None) => &self.snapshot.selected,
        }
    }

    /// The records of the nodes which have some for the key values of a
    /// context of the app (`None`: the main scope).
    pub(crate) fn annotations_in(
        &self,
        context: Option<ContextId>,
    ) -> &std::collections::BTreeMap<NodeId, NodeAnnotations> {
        let tab = context.and_then(|c| self.snapshot.contexts.iter().find(|s| s.id == c));
        tab.map_or(&self.snapshot.annotations, |found| &found.annotations)
    }

    /// The scope a tab shows: the one it is pinned to, else the selected one.
    pub(crate) fn scope_of(&self, fixed: &Fixed) -> Option<ScopeId> {
        fixed
            .scope
            .or_else(|| self.selected_scope().map(|s| s.id))
    }

    /// The context what is done in a tab is done in (`None`: the main scope):
    /// the scope it is pinned to, else the selected one.
    pub(crate) fn acting_context(&self, fixed: &Fixed) -> Option<ContextId> {
        match fixed.scope {
            Some(scope) => self.scope(scope).filter(|s| !s.main).map(|s| s.context),
            None => self.panel_context(),
        }
    }

    /// The scope `id` if Plexure made it and nothing renamed it since.
    pub(crate) fn made_scope(&self, id: ScopeId) -> Option<&ScopeSnapshot> {
        self.scope(id).filter(|s| s.made.is_some())
    }

    /// Pins a following tab to the selected scope.
    pub(crate) fn pin(&mut self, tab: &Tab) {
        let selected = self.selected_scope().map(|s| s.id);
        if self.fixed(tab).is_some_and(|f| !f.pinned()) {
            self.place(tab, selected);
        }
    }

    /// Pins a tab to a scope, or with `None` has it follow the selected one.
    /// Where a tab of the same thing is open already, that one is shown and
    /// this one closes, once everything is drawn.
    pub(crate) fn place(&mut self, tab: &Tab, scope: Option<ScopeId>) {
        let views = self.views_of(tab);
        let twin = (views.iter())
            .find(|&&(i, open, pin)| open && pin == scope && i != instance(tab));
        match twin {
            Some(&(i, ..)) => self.merging.push((tab.clone(), with_instance(tab, i))),
            None => {
                if let Some(fixed) = self.fixed_mut(tab) {
                    fixed.scope = scope;
                }
            }
        }
    }

    /// Closes the tabs which [`Self::place`] found to be there twice.
    pub(crate) fn merge_tabs(&mut self, ctx: &Context) {
        for (gone, kept) in std::mem::take(&mut self.merging) {
            self.close(&gone);
            self.focusing = Some(kept);
            ctx.request_repaint();
        }
    }

    pub(crate) fn fixed(&self, tab: &Tab) -> Option<&Fixed> {
        match tab {
            Tab::Table(target) => self.tables.get(target).map(|v| &v.fixed),
            Tab::Image(target) => self.images.get(target).map(|v| &v.fixed),
            Tab::Value(key) => self.trees.get(key).map(|v| &v.fixed),
            _ => None,
        }
    }

    /// Gives a tab the title the user chose, or its own again.
    pub(crate) fn set_title(&mut self, tab: &Tab, title: Option<String>) {
        if let Some(fixed) = self.fixed_mut(tab) {
            fixed.title = title.filter(|t| !t.trim().is_empty());
        }
    }

    pub(crate) fn fixed_mut(&mut self, tab: &Tab) -> Option<&mut Fixed> {
        match tab {
            Tab::Table(target) => self.tables.get_mut(target).map(|v| &mut v.fixed),
            Tab::Image(target) => self.images.get_mut(target).map(|v| &mut v.fixed),
            Tab::Value(key) => self.trees.get_mut(key).map(|v| &mut v.fixed),
            _ => None,
        }
    }

    /// Tells the session about the contexts the open tabs need, if that
    /// changed: makes those which are new, moved or have other values, parents
    /// first, says what they have in view and drops those nothing needs any
    /// more. A following tab is below the selected scope; a pinned one whose
    /// scope was deleted is pinned to the one the session moved it to. Also
    /// says what the scope the inputs show has in view, which is all that is not
    /// on demand, as for the main scope, and which scopes the tabs are pinned to.
    pub(crate) fn sync_contexts(&mut self, ctx: &Context) {
        let selected = self.selected_scope().map(|s| s.id);
        let panel = self.selected_scope().filter(|s| !s.main).map(|s| s.context);
        let Self {
            snapshot,
            tables,
            images,
            trees,
            contexts,
            docking,
            ..
        } = self;
        let graph = &snapshot.graph;
        let scopes = &snapshot.scopes;
        let main = scopes.iter().find(|s| s.main).map(|s| s.id);
        // Where the session put a tab whose scope is gone.
        let moved_to = |id: Option<ContextId>| {
            let parent = snapshot.contexts.iter().find(|c| Some(c.id) == id)?.parent;
            match parent == ROOT_CONTEXT {
                true => main,
                false => scopes.iter().find(|s| s.context == parent).map(|s| s.id),
            }
        };
        let browsers_compute = !snapshot.computes_browser_nodes;
        let mut wanted = BTreeMap::new();
        let mut visit = |tab: Tab, open: bool, fixed: &mut Fixed| {
            let Some(node) = tab_node(&tab) else {
                // What a node displayed is read from the scope the tab is a
                // leaf of.
                fixed.id = None;
                if open && is_debug_tab(&tab) {
                    if gone_from(scopes, fixed.scope) {
                        fixed.scope = selected;
                    }
                    let shown = fixed.scope.or(selected);
                    let scope = shown.and_then(|s| scopes.iter().find(|x| x.id == s));
                    fixed.id = scope.filter(|s| !s.main).map(address);
                }
                return;
            };
            if !open {
                fixed.id = None;
                return;
            }
            if gone_from(scopes, fixed.scope) {
                fixed.scope = moved_to(fixed.id).or(selected);
            }
            let shown = fixed.scope.or(selected);
            // What is drawn on an image is computed there too.
            let demand = shown_with(graph, &tab, node);
            let front = match docking.visible(&tab) {
                true => demand.clone(),
                false => BTreeSet::new(),
            };
            // Browsers compute the browser nodes of the main scope.
            let browser = graph.nodes().iter().any(|n| n.name == node && n.browser);
            if browser && browsers_compute && shown == main {
                fixed.id = None;
                return;
            }
            let id = *fixed.id.get_or_insert_with(|| contexts.allocate());
            // While loading, nothing is known of the scopes.
            if graph.is_empty() {
                return;
            }
            let parent = shown.and_then(|s| scopes.iter().find(|x| x.id == s));
            let context = Wanted {
                parent: parent.map_or(ROOT_CONTEXT, address),
                demand,
                front,
            };
            wanted.insert(id, context);
        };
        for (target, view) in tables.iter_mut() {
            visit(Tab::Table(target.clone()), view.open, &mut view.fixed);
        }
        for (target, view) in images.iter_mut() {
            visit(Tab::Image(target.clone()), view.open, &mut view.fixed);
        }
        for (key, view) in trees.iter_mut() {
            visit(Tab::Value(key.clone()), view.open, &mut view.fixed);
        }
        // The outputs of the scope the inputs show: what the main scope
        // computes is computed there.
        let everything: BTreeSet<String> = (graph.nodes().iter())
            .filter(|n| !graph.on_demand(n.id))
            .map(|n| n.name.clone())
            .collect();
        let in_view: BTreeMap<ContextId, BTreeSet<String>> = panel
            .map(|context| (context, everything))
            .into_iter()
            .collect();
        let ready = !(snapshot.graph.is_empty() || snapshot.awaiting_restore);
        if !ready || !self.connected() {
            return;
        }
        let version = self.snapshot.graph_version;
        let Some(backend) = &mut self.backend else {
            return;
        };
        let told = &mut self.contexts.told;
        let gone: Vec<ContextId> = (told.keys())
            .filter(|id| !wanted.contains_key(id))
            .copied()
            .collect();
        for id in gone {
            // Gone with one above it.
            if told.remove(&id).is_none() {
                continue;
            }
            for below in below(told, id) {
                told.remove(&below);
            }
            backend.send(ctx, UiAction::DropContext { id });
        }
        for id in parents_first(&wanted) {
            let Wanted {
                parent,
                demand,
                front,
            } = wanted.remove(&id).expect("listed");
            if told.get(&id).is_none_or(|t| t.parent != parent) {
                backend.send(
                    ctx,
                    UiAction::SetContext {
                        id,
                        parent,
                        values: Vec::new(),
                    },
                );
                let entry = told.entry(id).or_insert(Told {
                    parent,
                    demand: None,
                });
                entry.parent = parent;
            }
            let entry = told.get_mut(&id).expect("told");
            let demand = (version, demand, front);
            if entry.demand.as_ref() != Some(&demand) {
                backend.send(
                    ctx,
                    UiAction::Demand {
                        graph_version: version,
                        nodes: demand.1.clone(),
                        visible: demand.2.clone(),
                        context: id,
                    },
                );
                entry.demand = Some(demand);
            }
        }
        // In scopes: what the inputs show now, and nothing for the one they
        // showed before.
        let shown = &mut self.contexts.scope_demand;
        let stale: Vec<ContextId> = (shown.keys())
            .filter(|c| !in_view.contains_key(c))
            .copied()
            .collect();
        for context in stale {
            shown.remove(&context);
            if self.snapshot.scopes.iter().any(|s| s.context == context) {
                backend.send(
                    ctx,
                    UiAction::Demand {
                        graph_version: version,
                        nodes: BTreeSet::new(),
                        visible: BTreeSet::new(),
                        context,
                    },
                );
            }
        }
        for (context, nodes) in in_view {
            let now = (version, nodes);
            if shown.get(&context) != Some(&now) {
                backend.send(
                    ctx,
                    UiAction::Demand {
                        graph_version: version,
                        nodes: now.1.clone(),
                        visible: BTreeSet::new(),
                        context,
                    },
                );
                shown.insert(context, now);
            }
        }
        // After the contexts, so that the session sees none of this UI left in
        // a scope it releases.
        self.tell_scopes(ctx);
    }

    /// Tells the session which scopes the open tabs are pinned to, if that
    /// changed: those they were pinned to and are not any more are released.
    fn tell_scopes(&mut self, ctx: &Context) {
        let tables = self.tables.values().map(|v| (v.open, v.fixed.scope));
        let images = self.images.values().map(|v| (v.open, v.fixed.scope));
        let trees = self.trees.values().map(|v| (v.open, v.fixed.scope));
        let mut used: BTreeSet<ScopeId> = (tables.chain(images).chain(trees))
            .filter_map(|(open, scope)| scope.filter(|_| open))
            .collect();
        // One Plexure made stays while it is selected, also without a tab: the
        // parameters show its values.
        let selected = self.selected_scope().filter(|s| s.made.is_some());
        used.extend(selected.map(|s| s.id));
        let file = &self.snapshot.graph_file;
        let version = self.snapshot.graph_version;
        // Those of another file are no business of this session.
        let before = self.contexts.held.as_ref().filter(|h| &h.file == file);
        let same = before.is_some_and(|h| h.version == Some(version) && h.scopes == used);
        let released: BTreeSet<ScopeId> = before
            .map(|h| h.scopes.difference(&used).copied().collect())
            .unwrap_or_default();
        if same || (before.is_none() && used.is_empty()) {
            return;
        }
        let Some(backend) = &mut self.backend else {
            return;
        };
        let action = UiAction::UseScopes {
            ui: self.ui_id.clone(),
            used: used.clone(),
            released,
        };
        backend.send(ctx, action);
        self.contexts.held = Some(Held {
            file: file.clone(),
            version: Some(version),
            scopes: used,
        });
    }

    /// Asks the session for a scope below that of `tab` which sets the values
    /// its node has there, for it (or with `copy` another tab of it) to be
    /// pinned to.
    pub(crate) fn make_scope(&mut self, ctx: &Context, tab: &Tab, copy: Option<bool>) {
        let Some(node) = tab_node(tab) else {
            return;
        };
        let graph = &self.snapshot.graph;
        let Some(id) = graph.nodes().iter().find(|n| n.name == node).map(|n| n.id) else {
            return;
        };
        let Some(fixed) = self.fixed(tab) else {
            return;
        };
        let context = fixed.context();
        let Some(mut scope) = self.scope_of(fixed).and_then(|s| self.scope(s)) else {
            return;
        };
        // Beside the one Plexure made for the tab copied, not below it.
        if copy.is_some()
            && scope.made.is_some()
            && let Some(parent) = scope.parent.and_then(|p| self.scope(p))
        {
            scope = parent;
        }
        let params = match self.snapshot.contexts.iter().find(|c| Some(c.id) == context) {
            Some(found) => &found.params,
            None => &scope.params,
        };
        let values = (upstream_parameters(graph, id).into_iter())
            .filter_map(|key| {
                let param = params.iter().find(|p| p.key == key)?;
                let usable = param.state.error.is_none() && !param.unused;
                let text = param.state.text.clone().filter(|_| usable)?;
                Some((key, Some(text)))
            })
            .collect();
        let parent = scope.id;
        let then = copy.map_or(Then::Pin, Then::Copy);
        self.ask_for_scope(ctx, parent, values, tab.clone(), then);
    }

    /// Asks the session for a scope below `parent` which sets `values`.
    fn ask_for_scope(
        &mut self,
        ctx: &Context,
        parent: ScopeId,
        values: Vec<(ParamKey, Option<String>)>,
        tab: Tab,
        then: Then,
    ) {
        if self.offline {
            return;
        }
        let Some(backend) = &mut self.backend else {
            return;
        };
        self.contexts.made += 1;
        let request = format!("{}/{}", self.ui_id, self.contexts.made);
        let action = UiAction::MakeScope {
            parent,
            values,
            ui: self.ui_id.clone(),
            request: request.clone(),
        };
        backend.send(ctx, action);
        self.contexts.making.push(Making {
            request,
            tab,
            then,
            until: ctx.input(|i| i.time) + AWAIT_SECONDS,
        });
        ctx.request_repaint();
    }

    /// Opens the node of a note with the values it was written with: its tab,
    /// pinned to a scope Plexure makes for them, or one there is already; the
    /// scope selected instead where the node has no tab. What of the values
    /// cannot be had any more is left out.
    pub(crate) fn open_note(&mut self, ctx: &Context, note: &Note) {
        let graph = &self.snapshot.graph;
        let restored = note.restore(graph);
        let Some(node) = restored.node.and_then(|id| graph.node(id)) else {
            return;
        };
        let (id, name, view) = (node.id, node.name.clone(), node.view);
        // Without an annotation saying so, by the result there is now.
        let view = view.or_else(|| match self.state_in(id, self.panel_context()) {
            Some(NodeState::Done { output, .. }) if output.table.is_some() => Some(ViewKind::Table),
            Some(NodeState::Done { output, .. }) if output.image.is_some() => Some(ViewKind::Image),
            Some(NodeState::Done { output, .. }) if output.tree => Some(ViewKind::Value),
            _ => None,
        });
        let (tab, figure) = match view {
            Some(ViewKind::Table) => (Some(Tab::Table(Target::result(&name))), false),
            Some(view @ (ViewKind::Image | ViewKind::Plot)) => {
                let tab = Tab::Image(Target::result(&name));
                (Some(tab), view == ViewKind::Plot)
            }
            Some(ViewKind::Value) => (Some(Tab::Value((name, 0))), false),
            Some(ViewKind::Plugin(_)) | None => (None, false),
        };
        self.selection.only(Selection::Node(id));
        let values: BTreeMap<ParamKey, String> = restored
            .values
            .iter()
            .filter_map(|(key, text)| Some((*key, text.clone()?)))
            .collect();
        // Without values there is no scope to make.
        if values.is_empty() {
            if let Some(tab) = tab {
                let tab = self.following_tab(tab);
                self.open_tab(tab, figure, None);
            }
            return;
        }
        let made = self.snapshot.scopes.iter().find(|s| {
            let set = s.values.iter();
            let set: BTreeMap<ParamKey, String> = set
                .filter_map(|(key, text)| Some((*key, text.clone()?)))
                .collect();
            s.made.is_some() && set == values
        });
        if let Some(scope) = made.map(|s| s.id) {
            match tab {
                Some(tab) => self.open_pinned(&tab, figure, scope),
                None => self.select_scope(scope),
            }
            return;
        }
        // Beside one Plexure made, not below it.
        let mut parent = self.selected_scope();
        while let Some(scope) = parent.filter(|s| s.made.is_some()) {
            parent = scope.parent.and_then(|p| self.scope(p));
        }
        let Some(parent) = parent.map(|s| s.id) else {
            return;
        };
        let then = match tab {
            Some(_) => Then::Open(figure),
            None => Then::Select,
        };
        let tab = tab.unwrap_or(Tab::Journal);
        self.ask_for_scope(ctx, parent, restored.values, tab, then);
    }

    /// Shows the tab of what `tab` shows which is pinned to `scope`, opening
    /// one if there is none.
    fn open_pinned(&mut self, tab: &Tab, figure: bool, scope: ScopeId) {
        let views = self.views_of(tab);
        let open = |i: u32| views.iter().any(|v| v.1 && v.0 == i);
        let found = views.iter().find(|v| v.1 && v.2 == Some(scope));
        match found {
            Some(&(i, ..)) => self.focusing = Some(with_instance(tab, i)),
            None => {
                let free = (0..).find(|&i| !open(i)).expect("a free instance");
                self.open_tab(with_instance(tab, free), figure, Some(Fixed::at(Some(scope))));
            }
        }
    }

    /// Opens a tab, or shows it if it is open: unlike a button's request, which
    /// closes the one in front.
    fn open_tab(&mut self, tab: Tab, figure: bool, fixed: Option<Fixed>) {
        let open = match &tab {
            Tab::Table(target) => self.tables.get(target).is_some_and(|v| v.open),
            Tab::Image(target) => self.images.get(target).is_some_and(|v| v.open),
            Tab::Value(key) => self.trees.get(key).is_some_and(|v| v.open),
            _ => false,
        };
        if open {
            self.focusing = Some(tab);
        } else {
            self.requests.push(Request {
                fixed,
                ..Request::new(tab, figure)
            });
        }
    }



    /// Pins tabs to the scopes made for them as soon as they are there.
    pub(crate) fn pin_to_made_scopes(&mut self, now: f64) {
        let mut waiting = std::mem::take(&mut self.contexts.making);
        waiting.retain(|making| {
            let found = (self.snapshot.scopes.iter())
                .find(|s| s.made.as_deref() == Some(&making.request))
                .map(|s| s.id);
            let Some(scope) = found else {
                return now <= making.until;
            };
            match making.then {
                Then::Copy(figure) => self.open_copy(&making.tab, figure, scope),
                Then::Open(figure) => self.open_pinned(&making.tab, figure, scope),
                Then::Select => self.select_scope(scope),
                Then::Pin => {
                    let open = self.views_of(&making.tab).into_iter();
                    let open = open.filter(|v| v.1).any(|v| v.0 == instance(&making.tab));
                    match self.fixed_mut(&making.tab).filter(|_| open) {
                        Some(fixed) => fixed.scope = Some(scope),
                        // Closed meanwhile: released right away.
                        None => {
                            if let Some(held) = &mut self.contexts.held {
                                held.scopes.insert(scope);
                            }
                        }
                    }
                }
            }
            false
        });
        self.contexts.making = waiting;
    }

    /// Opens another tab of what `tab` shows, pinned to `scope`.
    fn open_copy(&mut self, tab: &Tab, figure: bool, scope: ScopeId) {
        let taken = self.views_of(tab).into_iter().map(|v| v.0);
        let new = with_instance(tab, taken.max().unwrap_or(0) + 1);
        self.requests.push(Request {
            fixed: Some(Fixed::at(Some(scope))),
            ..Request::new(new, figure)
        });
    }

    /// Opens another tab of what `tab` shows, pinned to a scope of its own
    /// with the values in effect there, once the session made it.
    pub(crate) fn duplicate(&mut self, ctx: &Context, tab: &Tab) {
        let figure = matches!(tab, Tab::Image(target)
            if self.images.get(target).is_some_and(|v| v.figure));
        self.make_scope(ctx, tab, Some(figure));
    }

    /// Notes that a tab is to be duplicated, once it is drawn.
    pub(crate) fn duplicate_later(&mut self, tab: Tab) {
        self.duplicating = Some(tab);
    }
}

/// The tab of what `tab` shows with another instance.
fn with_instance(tab: &Tab, instance: u32) -> Tab {
    match tab {
        Tab::Table(target) => Tab::Table(Target {
            instance,
            ..target.clone()
        }),
        Tab::Image(target) => Tab::Image(Target {
            instance,
            ..target.clone()
        }),
        Tab::Value((key, _)) => Tab::Value((key.clone(), instance)),
        other => other.clone(),
    }
}

/// The bar at the top of a result tab: the button which pins it to a scope, the
/// one which pins it to values of its own, and what acts on the node.
pub(crate) fn bar(app: &mut PlexureApp, ui: &mut Ui, tab: &Tab) {
    let node = tab_node(tab);
    if node.is_none() && !is_debug_tab(tab) {
        return;
    }
    let graph = &app.snapshot.graph;
    let id = node.and_then(|node| graph.nodes().iter().find(|n| n.name == node).map(|n| n.id));
    if node.is_some() && id.is_none() {
        return;
    }
    let Some(fixed) = app.fixed(tab) else {
        return;
    };
    let parameterized = id.is_some_and(|id| !upstream_parameters(graph, id).is_empty());
    let context = fixed.context();
    let acting = app.acting_context(fixed);
    let pinned = fixed.pinned();
    let shown = app.scope_of(fixed);
    // Of a scope Plexure made for it, what it sets.
    let made = fixed.scope.and_then(|s| app.made_scope(s));
    let values = made.map(|s| (s.id, summary(graph, s, " · ")));
    let name = tab_name(tab);
    let mut pin = false;
    let mut own = false;
    let mut edit = false;
    let mut duplicate = false;
    // Without parameters and other scopes there is nothing to pin it to.
    let pinnable = pinned || parameterized || app.several_scopes();
    if id.is_none() && !pinnable {
        return;
    }
    let connected = app.connected();
    let mut note = false;
    ui.horizontal_wrapped(|ui| {
        if pinnable {
            let button = ui.add(egui::Button::new(format!("{} Pin", icons::PIN)).selected(pinned));
            button.widget_info(|| {
                let what = format!("pin {name}");
                egui::WidgetInfo::selected(egui::Role::Button, true, pinned, what)
            });
            let scope = app.scope_name(shown);
            let hint = match pinned {
                true => format!("Pinned to {scope}: click to follow the selected scope again"),
                false => format!("Keep this tab in {scope}, whichever scope is selected"),
            };
            pin = button.on_hover_text(hint).clicked();
        }
        if let Some((_, values)) = &values {
            let button = ui.add(egui::Button::new(icons::RENAME).small());
            button.widget_info(|| {
                let what = format!("edit values of {name}");
                egui::WidgetInfo::labeled(egui::Role::Button, true, what)
            });
            let hint = "Edit the values: select the scope of this tab, so that the \
                        parameters are its";
            edit = button.on_hover_text(hint).clicked();
            ui.add(egui::Label::new(egui::RichText::new(values).strong()).truncate());
        } else if parameterized {
            let button = ui.button(format!("{} Pin values", icons::PIN));
            button.widget_info(|| {
                let what = format!("values of {name}");
                egui::WidgetInfo::labeled(egui::Role::Button, true, what)
            });
            let hint = "Pin to a new scope with the values the node has now: the tab then \
                        stays as it is when the scope above changes";
            own = button.on_hover_text(hint).clicked();
        }
        if parameterized {
            let copy = ui.add(egui::Button::new(icons::DUPLICATE).small());
            copy.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("duplicate {name}"))
            });
            let hint = "Duplicate tab: another tab of this, pinned to a new scope with the \
                        same values, to change them";
            duplicate = copy.on_hover_text(hint).clicked();
        }
        if id.is_some() {
            let button = ui.add_enabled(connected, egui::Button::new(icons::NOTE).small());
            button.widget_info(|| {
                let what = format!("add note on {name}");
                egui::WidgetInfo::labeled(egui::Role::Button, connected, what)
            });
            let hint = "Add note: write a note on this result into the journal, with the \
                        values it shows";
            note = button.on_hover_text(hint).clicked();
        }
        if let (Some(id), Some(context)) = (id, context) {
            let acting = acting.unwrap_or(ROOT_CONTEXT);
            actions(app, ui, id, context, acting, &name);
        }
    });
    if note && let Some(id) = id {
        app.add_note(id, context);
        ui.ctx().request_repaint();
    }
    if own {
        app.make_scope(ui.ctx(), tab, None);
    }
    if edit && let Some((scope, _)) = values {
        app.select_scope(scope);
        app.focusing = Some(Tab::Live);
        ui.ctx().request_repaint();
    }
    if pin {
        match pinned {
            true => app.place(tab, None),
            false => app.pin(tab),
        }
        ui.ctx().request_repaint();
    }
    if duplicate {
        app.duplicate_later(tab.clone());
    }
}

impl PlexureApp {
    /// Whether `tab` shows a result of a node which is disabled.
    pub(crate) fn shows_disabled(&self, tab: &Tab) -> bool {
        let name = match tab {
            Tab::Table(target) if !target.stored => &target.node,
            Tab::Image(target) => &target.node,
            Tab::Value(key) => &key.0,
            _ => return false,
        };
        let name = crate::value_view::split_key(name).0;
        let context = self.fixed(tab).and_then(|f| f.context());
        let mut nodes = self.snapshot.graph.nodes().iter();
        let node = nodes.find(|n| n.name == name);
        node.is_some_and(|n| self.is_disabled(n.id, context))
    }
}

/// What acts on the node shown in a tab, as context `shown` has it: Recompute,
/// and Confirm or Resume where it waits for them, done in context `context` (see
/// [`PlexureApp::acting_context`]).
fn actions(
    app: &mut PlexureApp,
    ui: &mut Ui,
    id: NodeId,
    shown: ContextId,
    context: ContextId,
    name: &str,
) {
    let state = app.state_in(id, Some(shown)).cloned();
    let mut action = None;
    match state {
        Some(NodeState::Blocked { node, run }) => {
            let button = ui.add_enabled(app.reaches(run), egui::Button::new(icons::CONFIRM));
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("confirm in {name}"))
            });
            let whose = app.snapshot.graph.node(node).map_or("?", |n| &n.name);
            let hint = format!("Confirm: run `{whose}` with the values this tab shows");
            if button.on_hover_text(hint).clicked() {
                action = Some(UiAction::Confirm { run, context });
            }
        }
        Some(NodeState::Cancelled { node }) => {
            let button = ui.add_enabled(app.can_compute(node), egui::Button::new(icons::RUN));
            button.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("run in {name}"))
            });
            if button.on_hover_text("Run again").clicked() {
                action = Some(UiAction::Resume { node, context });
            }
        }
        _ => {}
    }
    let computable = !matches!(
        state,
        None | Some(
            NodeState::Waiting
                | NodeState::Browser
                | NodeState::Idle
                | NodeState::Disabled { .. }
        )
    );
    let enabled = computable && app.connected();
    let outdated = app.outdated_in(id, Some(shown));
    let mut button = egui::Button::new(icons::RECOMPUTE).small();
    if outdated.is_some() {
        button = crate::live_view::highlighted(ui, button);
    }
    let button = ui.add_enabled(enabled, button);
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("recompute in {name}"))
    });
    let hint = "Recompute: with the values this tab shows, and what depends on it, \
                without using stored results";
    let hint = outdated.unwrap_or_else(|| hint.to_owned());
    if button.on_hover_text(hint).clicked() {
        action = Some(UiAction::Recompute { node: id, context });
    }
    if let Some(action) = action
        && let Some(backend) = &mut app.backend
    {
        backend.send(ui.ctx(), action);
        ui.ctx().request_repaint();
    }
}

impl PlexureApp {
    /// What the headers of the graph say of each node, for the values the
    /// outputs show (see [`Self::panel_context`]).
    pub(crate) fn node_marks(&self) -> Vec<crate::graph_view::NodeMarks> {
        let context = self.panel_context();
        let cached = match context {
            None => Some(&self.snapshot.cached),
            Some(c) => (self.snapshot.scopes.iter())
                .find(|s| s.context == c)
                .map(|s| &s.cached),
        };
        self.snapshot
            .graph
            .nodes()
            .iter()
            .map(|node| {
                let (cache, database) = crate::live_view::keeping(self, node.id);
                let persist = database.then_some(Ok(())).or_else(|| {
                    let off = self.snapshot.storing.disabled.get(&node.id)?;
                    (node.storage.persist && !self.debugged_in(self.panel_context(), &node.name))
                        .then(|| Err(off.clone()))
                });
                let result = match self.state_in(node.id, context) {
                    Some(plexure_core::NodeState::Done { origin, .. }) => Some(*origin),
                    _ => None,
                };
                crate::graph_view::NodeMarks {
                    cache,
                    persist,
                    confirm: node.confirm,
                    result,
                    cached_idle: cached.is_some_and(|set| set.contains(&node.id)),
                    previewing: self.previews.is_open(&node.name),
                    stored: self.snapshot.storing.tables.contains_key(&node.id),
                    faded: self.faded(node.id, context),
                    disabled: self.is_disabled(node.id, context),
                    switch: Some(self.switch_of(node.id)),
                }
            })
            .collect()
    }
}

/// The nodes a tab shows: its own, and for an image what is drawn on it.
pub(crate) fn shown_with(graph: &Graph, tab: &Tab, node: &str) -> BTreeSet<String> {
    let overlays = match tab {
        Tab::Image(_) => graph.nodes().iter().find(|n| n.name == node),
        _ => None,
    };
    let overlays = overlays.into_iter().flat_map(|n| &n.overlays);
    let overlays = overlays.filter_map(|&o| Some(graph.node(o)?.name.clone()));
    std::iter::once(node.to_owned()).chain(overlays).collect()
}
