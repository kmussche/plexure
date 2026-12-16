//! Tabs as leaves of the tree of scopes. A table, image, plot or value tab is a
//! scope of its own, a leaf below a scope ([`crate::scopes`]): it shows its node
//! from a context of the session ("Contexts" in the specification) which sets
//! the parameter values the tab fixes and takes all others from that scope, and
//! those above it. A tab **follows** the selected scope, until the user **pins**
//! it to one ("📌 Pin", or "📌 Pin values", which also sets values in it). Tabs
//! are told apart by [`Target::instance`], so that one node can be open in
//! several, each in another scope or with other values.
//!
//! The app works out which contexts it needs from the open tabs every frame
//! ([`PlexureApp::sync_contexts`]) and tells the session what differs from what it
//! told before, so that closing a tab, moving it to another scope, a reload, a
//! restart or a new connection need nothing of their own. A tab of a node which
//! browsers compute, in the main scope and with no values, is shown from the main
//! scope itself, where the browser computes it.
//!
//! What the user does in a pinned tab acts in its context: Recompute, Confirm,
//! Resume, selecting a row (which fixes what it sets), editing metadata. In a
//! following tab it acts in the selected scope
//! ([`PlexureApp::acting_context`]).

use crate::parameter_state::Inherited;
use crate::dock::Tab;
use crate::live_view::warning_symbol;
use crate::persist::pairs;
use crate::scopes::{ScopeId, address};
use crate::value_view::{Target, split_key};
use crate::{PlexureApp, Request, icons, live_view};
use egui::{Context, Ui};
use plexure_core::{
    ContextId, Graph, NodeAnnotations, NodeId, NodeState, Param, ParamKey, ParamState,
    ROOT_CONTEXT, RunContext, ScopeSnapshot, Selected, Snapshot, UiAction,
};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What a parameter is across reloads and restarts: its label and type, as
/// saved values ([`plexure_core::SavedValue`]) are found again.
pub(crate) type Identity = (String, String);

/// The values a tab fixes, as text (`None` is no value), by parameter.
pub(crate) type FixedValues = BTreeMap<Identity, Option<String>>;

/// Values as the session has them, ordered by parameter.
type Values = Vec<(ParamKey, Option<String>)>;

/// What a tab shows of a node whose context the session has not made yet.
static PENDING: NodeState = NodeState::Pending;

/// How many of the values told a context are remembered, to tell what the
/// session changed itself from what it was told.
const LATELY: usize = 8;

/// The parameter values a tab fixes, and the scope it is in.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Fixed {
    #[serde(with = "pairs")]
    pub values: FixedValues,
    /// The scope the tab is pinned to: the values it does not fix are those of
    /// that scope. `None` while it follows the selected one, and then it fixes
    /// none.
    pub scope: Option<ScopeId>,
    /// A title the user gave the tab instead of the name of the node; the
    /// marks for scope and values stay.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The app's id of the context of the tab, given while it is open (but of
    /// a tab shown from the main scope itself).
    #[serde(skip)]
    pub(crate) id: Option<ContextId>,
    /// Why values were dropped, said in the tab.
    #[serde(skip)]
    dropped: Vec<String>,
    /// Whether the values are shown to be changed.
    #[serde(skip)]
    editing: bool,
}

impl Fixed {
    /// The context of the app the tab is shown from; `None` is the main scope.
    pub fn context(&self) -> Option<ContextId> {
        self.id
    }

    pub fn with(values: FixedValues, scope: Option<ScopeId>) -> Self {
        Self {
            values,
            scope,
            ..Self::default()
        }
    }

    pub fn pinned(&self) -> bool {
        self.scope.is_some()
    }

    /// Makes the tab follow the selected scope again, without values of its own.
    fn unpin(&mut self) {
        self.scope = None;
        self.values.clear();
        self.dropped.clear();
        self.editing = false;
    }

    /// With `values`, shown to be changed.
    fn to_change(values: FixedValues, scope: Option<ScopeId>) -> Self {
        Self {
            editing: true,
            ..Self::with(values, scope)
        }
    }

    /// What closing the tab does: its pin, values and title go with it, so that
    /// a tab opened again follows the selected scope.
    pub fn close(&mut self) {
        self.unpin();
        self.title = None;
        self.id = None;
    }
}

/// Where an editor of a parameter writes: the scope the inputs show, or the
/// values a tab fixes.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Dest {
    /// The scope the inputs show.
    Root,
    Tab(Tab),
}

/// A context the app needs.
#[derive(Clone, Debug, PartialEq)]
struct Wanted {
    parent: ContextId,
    values: Values,
    /// What it has in view, by node name.
    demand: BTreeSet<String>,
    /// Of that, what is in a tab in front.
    front: BTreeSet<String>,
}

/// What the session was told of a context.
#[derive(Clone, Debug)]
struct Told {
    parent: ContextId,
    values: Values,
    /// The values told lately, the latest last: a snapshot with one of them
    /// says nothing new.
    lately: Vec<Values>,
    /// What it was told is in view, and of that in front, with the graph
    /// version.
    demand: Option<(u64, BTreeSet<String>, BTreeSet<String>)>,
}

/// The contexts of the app, as far as the session is concerned.
#[derive(Debug, Default)]
pub(crate) struct Contexts {
    /// The last id given; ids are not given again.
    last: ContextId,
    told: BTreeMap<ContextId, Told>,
    /// The values snapshots said each context sets, as of the last one.
    seen: BTreeMap<ContextId, Values>,
    /// What the session was told is in view in scopes (the one the inputs show),
    /// by their address, with the graph version.
    scope_demand: BTreeMap<ContextId, (u64, BTreeSet<String>)>,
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
                values: c.values.clone(),
                lately: vec![c.values.clone()],
                demand: None,
            };
            (c.id, told)
        });
        self.told = told.collect();
        self.seen = (snapshot.contexts.iter())
            .map(|c| (c.id, c.values.clone()))
            .collect();
        self.scope_demand.clear();
        let made = snapshot.contexts.iter().map(|c| c.id).max();
        self.last = self.last.max(made.unwrap_or(ROOT_CONTEXT));
    }

    /// Forgets what the session was told: it may be another one, so it is told
    /// everything again.
    pub fn forget(&mut self) {
        self.told.clear();
        self.seen.clear();
        self.scope_demand.clear();
    }
}

/// What parameter `key` is across reloads.
pub(crate) fn identity(graph: &Graph, key: ParamKey) -> Identity {
    (
        graph.parameter_label(key),
        graph.parameter_type(key).to_owned(),
    )
}

fn keys_by_identity(graph: &Graph) -> HashMap<Identity, ParamKey> {
    let keys = graph.parameter_keys().into_iter();
    keys.map(|key| (identity(graph, key), key)).collect()
}

/// The node a tab can fix values for, by name: that of a result or of what is
/// inside it, not of stored results or what a node displayed.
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
/// several scopes and ` 📌n` for the values it fixes, or ` 📌` with neither;
/// and ` (k)` to tell duplicates apart which neither does. At
/// most [`TITLE_LENGTH`] characters.
pub(crate) fn short_title(app: &PlexureApp, tab: &Tab) -> Option<String> {
    let (icon, name) = icon_and_name(app, tab)?;
    let fixed = app.fixed(tab);
    let name = fixed.and_then(|f| f.title.as_deref()).unwrap_or(&name);
    let scope = fixed.and_then(|f| f.scope).filter(|_| app.several_scopes());
    let scope = scope.map(|s| format!(" · {}", app.scope_name(Some(s))));
    let values = fixed.map(|f| f.values.len()).filter(|n| *n > 0);
    let values = values.map(|n| format!(" {}{n}", icons::PIN));
    let pinned = fixed.is_some_and(Fixed::pinned);
    let plain = scope.is_none() && values.is_none();
    let mut marks = scope.unwrap_or_default() + &values.unwrap_or_default();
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
/// scope, the values it fixes and which duplicate it is.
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
    if let Some(fixed) = fixed.filter(|f| !f.values.is_empty()) {
        lines.push(format!("Fixed values: {}", summary(&fixed.values, ", ")));
    }
    if instance(tab) > 0 {
        lines.push(format!("Duplicate {} of this result", instance(tab) + 1));
    }
    Some(lines.join("\n"))
}

/// The colour a result tab is tinted with: that of the scope it is pinned to
/// while there are several, or a neutral one when it only fixes values; none for
/// the others.
pub(crate) fn tint(app: &PlexureApp, tab: &Tab) -> Option<egui::Color32> {
    let fixed = app.fixed(tab)?;
    match fixed.scope {
        Some(scope) if app.several_scopes() => Some(crate::scopes::color(scope)),
        _ if !fixed.values.is_empty() => Some(egui::Color32::from_rgb(130, 140, 160)),
        _ => None,
    }
}

/// `label=value` for each, joined by `separator`.
pub(crate) fn summary(values: &FixedValues, separator: &str) -> String {
    let each = values.iter().map(|((label, _), text)| match text {
        Some(text) => format!("{label}={text}"),
        None => format!("{label} unset"),
    });
    each.collect::<Vec<_>>().join(separator)
}

/// Drops the values of parameters not in `keys`, saying why.
fn drop_gone(values: &mut FixedValues, keys: &HashMap<Identity, ParamKey>) -> Vec<String> {
    let gone: Vec<Identity> = (values.keys())
        .filter(|identity| !keys.contains_key(*identity))
        .cloned()
        .collect();
    let said = gone.into_iter().map(|identity| {
        values.remove(&identity);
        let (label, ty) = identity;
        format!(
            "There is no parameter `{label}` of type `{ty}` any more: its value is no longer \
             fixed"
        )
    });
    said.collect()
}

/// The values as the session has them.
fn values_of(values: &FixedValues, keys: &HashMap<Identity, ParamKey>) -> Values {
    let mut values: Values = (values.iter())
        .filter_map(|(identity, text)| Some((*keys.get(identity)?, text.clone())))
        .collect();
    values.sort();
    values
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
    /// What a run was for, in words: the inputs, a scope, a tab with values of
    /// its own, or what an input overriding parameters takes in one of them.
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
                    (None, Some((node, _))) => format!("a tab of `{node}` with values of its own"),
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
    /// its own if it is pinned, else the selected scope.
    pub(crate) fn acting_context(&self, fixed: &Fixed) -> Option<ContextId> {
        match fixed.pinned() {
            true => fixed.context(),
            false => self.panel_context(),
        }
    }

    /// Pins a following tab to the selected scope.
    pub(crate) fn pin(&mut self, tab: &Tab) {
        let selected = self.selected_scope().map(|s| s.id);
        if let Some(fixed) = self.fixed_mut(tab) {
            fixed.scope = fixed.scope.or(selected);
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

    /// Gives a parameter a value where an editor writes to.
    pub(crate) fn enter(
        &mut self,
        ctx: &Context,
        dest: &Dest,
        key: ParamKey,
        text: Option<String>,
    ) {
        // Nothing takes a value away.
        if text.is_none() {
            return;
        }
        let Dest::Tab(tab) = dest else {
            return self.set_parameter(ctx, key, text);
        };
        // Such as of a field left because it was disabled.
        if self.offline {
            return;
        }
        let identity = identity(&self.snapshot.graph, key);
        self.fix(tab, identity, Some(text));
        ctx.request_repaint();
    }

    /// Fixes a value in a tab, or with `None` no longer.
    pub(crate) fn fix(&mut self, tab: &Tab, identity: Identity, text: Option<Option<String>>) {
        // Values are of a pinned tab only.
        self.pin(tab);
        // So that the tab shows its context from now on.
        let new = self.fixed(tab).is_some_and(|f| f.id.is_none());
        let id = new.then(|| self.contexts.allocate());
        let Some(fixed) = self.fixed_mut(tab) else {
            return;
        };
        fixed.id = fixed.id.or(id);
        fixed.dropped.clear();
        match text {
            Some(text) => fixed.values.insert(identity, text),
            None => fixed.values.remove(&identity),
        };
    }

    /// Tells the session about the contexts the open tabs need, if that
    /// changed: makes those which are new, moved or have other values, parents
    /// first, says what they have in view and drops those nothing needs any
    /// more. A following tab is below the selected scope; a pinned one whose
    /// scope was deleted is pinned to the one the session moved it to. Values of
    /// parameters which are gone are dropped, with a warning in the tab. Also
    /// says what the scope the inputs show has in view, which is all that is not
    /// on demand, as for the main scope.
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
        // While loading, nothing is known of the parameters.
        let keys = (!graph.is_empty()).then(|| keys_by_identity(graph));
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
                // What a node displayed has no values to fix, and is read from
                // the scope the tab is a leaf of.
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
            if let Some(keys) = &keys {
                let gone = drop_gone(&mut fixed.values, keys);
                fixed.dropped.extend(gone);
            }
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
            if browser && browsers_compute && fixed.values.is_empty() && shown == main {
                fixed.id = None;
                return;
            }
            let id = *fixed.id.get_or_insert_with(|| contexts.allocate());
            let Some(keys) = &keys else {
                return;
            };
            let parent = shown.and_then(|s| scopes.iter().find(|x| x.id == s));
            let context = Wanted {
                parent: parent.map_or(ROOT_CONTEXT, address),
                values: values_of(&fixed.values, keys),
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
            self.contexts.seen.remove(&id);
            for below in below(told, id) {
                told.remove(&below);
                self.contexts.seen.remove(&below);
            }
            backend.send(ctx, UiAction::DropContext { id });
        }
        for id in parents_first(&wanted) {
            let Wanted {
                parent,
                values,
                demand,
                front,
            } = wanted.remove(&id).expect("listed");
            let same = told
                .get(&id)
                .is_some_and(|t| t.parent == parent && t.values == values);
            if !same {
                backend.send(
                    ctx,
                    UiAction::SetContext {
                        id,
                        parent,
                        values: values.clone(),
                    },
                );
                let entry = told.entry(id).or_insert_with(|| Told {
                    parent,
                    values: values.clone(),
                    lately: Vec::new(),
                    demand: None,
                });
                entry.parent = parent;
                entry.values.clone_from(&values);
                entry.lately.push(values);
                if entry.lately.len() > LATELY {
                    entry.lately.remove(0);
                }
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
    }

    /// Takes what the session set in a context itself (a row selected in its
    /// tab) as values the tab fixes. Called with a new snapshot of the same graph.
    pub(crate) fn adopt_context_values(&mut self) {
        let graph = &self.snapshot.graph;
        let mut adopted = Vec::new();
        for context in &self.snapshot.contexts {
            let seen = (self.contexts.seen).insert(context.id, context.values.clone());
            let Some(told) = self.contexts.told.get_mut(&context.id) else {
                continue;
            };
            if seen.as_ref() == Some(&context.values) || told.lately.contains(&context.values) {
                continue;
            }
            told.values.clone_from(&context.values);
            told.lately.push(context.values.clone());
            if told.lately.len() > LATELY {
                told.lately.remove(0);
            }
            let values: FixedValues = (context.values.iter())
                .map(|(key, text)| (identity(graph, *key), text.clone()))
                .collect();
            adopted.push((context.id, values));
        }
        for (id, values) in adopted {
            let tables = self.tables.values_mut().map(|v| &mut v.fixed);
            let images = self.images.values_mut().map(|v| &mut v.fixed);
            let trees = self.trees.values_mut().map(|v| &mut v.fixed);
            let mut all = tables.chain(images).chain(trees);
            if let Some(fixed) = all.find(|f| f.id == Some(id)) {
                fixed.values = values;
            }
        }
    }

    /// Opens another tab of what `tab` shows, with the values in effect there
    /// fixed, ready to be changed.
    pub(crate) fn duplicate(&mut self, tab: &Tab) {
        let Some(node) = tab_node(tab) else {
            return;
        };
        let graph = &self.snapshot.graph;
        let Some(id) = graph.nodes().iter().find(|n| n.name == node).map(|n| n.id) else {
            return;
        };
        let context = self.fixed(tab).and_then(Fixed::context);
        let params = self.params_in(context);
        // The copy is pinned, as it fixes values.
        let scope = self.fixed(tab).and_then(|f| self.scope_of(f));
        let fixed = self
            .fixed(tab)
            .map(|f| f.values.clone())
            .unwrap_or_default();
        let values: FixedValues = (parameters(graph, id, &fixed).into_iter())
            .filter_map(|key| {
                let param = params.iter().find(|p| p.key == key)?;
                let usable = param.state.error.is_none() && !param.unused;
                let text = param.state.text.clone().filter(|_| usable)?;
                Some((identity(graph, key), Some(text)))
            })
            .chain(fixed)
            .collect();
        let (new, figure) = match tab {
            Tab::Table(target) => {
                let instance = next_instance(self.tables.keys(), target);
                (
                    Tab::Table(Target {
                        instance,
                        ..target.clone()
                    }),
                    false,
                )
            }
            Tab::Image(target) => {
                let instance = next_instance(self.images.keys(), target);
                let figure = self.images.get(target).is_some_and(|v| v.figure);
                (
                    Tab::Image(Target {
                        instance,
                        ..target.clone()
                    }),
                    figure,
                )
            }
            Tab::Value((key, _)) => {
                let taken = self.trees.keys().filter(|(k, _)| k == key).map(|(_, i)| *i);
                (
                    Tab::Value((key.clone(), taken.max().unwrap_or(0) + 1)),
                    false,
                )
            }
            _ => return,
        };
        self.requests.push(Request {
            fixed: Some(Fixed::to_change(values, scope)),
            ..Request::new(new, figure)
        });
    }

    /// Notes that a tab is to be duplicated, once it is drawn.
    pub(crate) fn duplicate_later(&mut self, tab: Tab) {
        self.duplicating = Some(tab);
    }
}

/// The instance a new tab of `target` gets, of those `taken` already.
fn next_instance<'a>(taken: impl Iterator<Item = &'a Target>, target: &Target) -> u32 {
    let of = |t: &'a Target| (&t.node, &t.path, &t.label, t.stored);
    let same =
        taken.filter(|t| of(t) == (&target.node, &target.path, &target.label, target.stored));
    same.map(|t| t.instance).max().unwrap_or(0) + 1
}

/// The parameters a tab of node `id` can fix: those its result may depend on,
/// whichever branches are chosen, and those it fixes already.
fn parameters(graph: &Graph, id: NodeId, fixed: &FixedValues) -> Vec<ParamKey> {
    let wide = graph.all_branches();
    let mut keys: Vec<ParamKey> = wide.parameter_set(id).iter().copied().collect();
    for key in graph.parameter_keys() {
        if !keys.contains(&key) && fixed.contains_key(&identity(graph, key)) {
            keys.push(key);
        }
    }
    keys
}

/// The bar at the top of a result tab: the button which pins it to a scope, the
/// values it fixes and the button which shows them to be changed, and what acts
/// on the node.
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
    let keys = id.map_or_else(Vec::new, |id| parameters(graph, id, &fixed.values));
    let context = fixed.context();
    let acting = app.acting_context(fixed);
    let pinned = fixed.pinned();
    let shown = app.scope_of(fixed);
    let editing = fixed.editing;
    let values = fixed.values.clone();
    let dropped = fixed.dropped.clone();
    let name = tab_name(tab);
    let mut pin = false;
    let mut toggle = false;
    let mut duplicate = false;
    // Without parameters and other scopes there is nothing to pin it to.
    let pinnable = pinned || !keys.is_empty() || app.several_scopes();
    if !pinnable && (id.is_none() || context.is_none()) {
        return;
    }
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
        if !keys.is_empty() {
            let text = format!("{} Pin values", icons::PIN);
            let button = ui.add(egui::Button::new(text).selected(editing));
            button.widget_info(|| {
                let what = format!("values of {name}");
                egui::WidgetInfo::selected(egui::Role::Button, true, editing, what)
            });
            let hint = "Pin with parameter values of its own: the tab then shows the node \
                        with them, whatever its scope says";
            toggle = button.on_hover_text(hint).clicked();
            if values.is_empty() {
                ui.weak(match shown.filter(|_| app.several_scopes()) {
                    Some(scope) => format!("as in {}", app.scope_name(Some(scope))),
                    None => "as in the parameters".to_owned(),
                });
            } else {
                let text = summary(&values, " · ");
                ui.add(egui::Label::new(egui::RichText::new(text).strong()).truncate());
            }
        }
        if !dropped.is_empty() {
            warning_symbol(ui).on_hover_text(dropped.join("\n"));
        }
        if !keys.is_empty() {
            let copy = ui.add(egui::Button::new(icons::DUPLICATE).small());
            copy.widget_info(|| {
                egui::WidgetInfo::labeled(egui::Role::Button, true, format!("duplicate {name}"))
            });
            let hint = "Duplicate tab: another tab of this, with the values fixed, to change them";
            duplicate = copy.on_hover_text(hint).clicked();
        }
        if let (Some(id), Some(context)) = (id, context) {
            let acting = acting.unwrap_or(ROOT_CONTEXT);
            actions(app, ui, id, context, acting, &name);
        }
    });
    if editing && let Some(id) = id {
        editors(app, ui, tab, id, &keys, &name);
    }
    if toggle {
        app.pin(tab);
        if let Some(fixed) = app.fixed_mut(tab) {
            fixed.editing = !editing;
        }
    }
    if pin {
        match pinned {
            true => {
                if let Some(fixed) = app.fixed_mut(tab) {
                    fixed.unpin();
                }
            }
            false => app.pin(tab),
        }
        ui.ctx().request_repaint();
    }
    if duplicate {
        app.duplicate_later(tab.clone());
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
            let hint = format!("Confirm: run `{whose}` with the values of this tab");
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
        None | Some(NodeState::Waiting | NodeState::Browser | NodeState::Idle)
    );
    let enabled = computable && app.connected();
    let button = ui.add_enabled(enabled, egui::Button::new(icons::RECOMPUTE).small());
    button.widget_info(|| {
        egui::WidgetInfo::labeled(egui::Role::Button, enabled, format!("recompute in {name}"))
    });
    let hint = "Recompute: with the values of this tab, and what depends on it, \
                without using stored results";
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

/// A row per parameter the tab can fix, with the value it takes and whether it
/// has it from its scope.
fn editors(
    app: &mut PlexureApp,
    ui: &mut Ui,
    tab: &Tab,
    id: NodeId,
    keys: &[ParamKey],
    name: &str,
) {
    let Some(fixed) = app.fixed(tab) else {
        return;
    };
    let context = fixed.context();
    let scope = fixed.scope;
    let values = fixed.values.clone();
    let here: Vec<Param> = app.params_in(context).to_vec();
    let root: Vec<Param> = app.snapshot.params.clone();
    let dest = Dest::Tab(tab.clone());
    egui::Grid::new(("tab values", name, id.0))
        .num_columns(2)
        .striped(true)
        .show(ui, |ui| {
            for &key in keys {
                let identity = identity(&app.snapshot.graph, key);
                let label = identity.0.clone();
                let fixed = values.get(&identity).cloned();
                let current = here.iter().chain(&root).find(|p| p.key == key);
                let Some(current) = current.cloned() else {
                    continue;
                };
                // What the scope of the tab has, which it takes without one.
                let above = scope
                    .and_then(|id| app.scope(id))
                    .and_then(|s| s.params.iter().find(|p| p.key == key))
                    .or_else(|| root.iter().find(|p| p.key == key));
                let inherited = Inherited {
                    set: fixed.is_some(),
                    parent: true,
                    value: above.and_then(|p| p.state.text.clone()),
                };
                ui.label(&label);
                let param = match fixed {
                    Some(text) => {
                        // Why the context does not take it, once it says.
                        let error = (current.state.text == text)
                            .then(|| current.state.error.clone())
                            .flatten();
                        Param {
                            state: ParamState {
                                text,
                                error,
                                entered: true,
                            },
                            pending: false,
                            unused: false,
                            ..current
                        }
                    }
                    None => Param {
                        state: ParamState {
                            text: inherited.value.clone(),
                            error: None,
                            entered: false,
                        },
                        ..current
                    },
                };
                let name = format!("{label} in {name}");
                ui.add_enabled_ui(!app.offline, |ui| {
                    live_view::editor(app, ui, &dest, &param, &name, &inherited, true);
                });
                ui.end_row();
            }
        });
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
