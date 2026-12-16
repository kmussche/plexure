//! The values of parameters, what they are limited to, and the recent values
//! of those with `keep_recent`: in the database if there is one to use, and for
//! as long as the engine does besides.
//!
//! Whether a value is usable depends on the nodes defining it, which this does
//! not look at: what needs that takes it as an argument.

use super::{Param, ParamState};
use crate::graph::{Binding, Graph, NodeId, ParamKey};
use crate::history::RunParam;
use crate::recent::{self, RecentValues};
use crate::saved::SavedValue;
use crate::select;
use crate::value::{Kind, Limits};
use std::collections::{BTreeMap, BTreeSet, HashMap};

#[derive(Debug, Default)]
pub(super) struct Params {
    values: BTreeMap<ParamKey, ParamState>,
    /// See [`Param::limits`]; those without any are not there.
    limits: BTreeMap<ParamKey, Limits>,
    /// See [`Param::unused`].
    unused: BTreeSet<ParamKey>,
    /// See [`Param::recent`], by what identifies parameters across reloads.
    recent: BTreeMap<(String, String), Vec<String>>,
    store: Option<Box<dyn RecentValues>>,
}

impl Params {
    pub(super) fn state(&self, key: ParamKey) -> Option<&ParamState> {
        self.values.get(&key)
    }

    pub(super) fn state_mut(&mut self, key: ParamKey) -> Option<&mut ParamState> {
        self.values.get_mut(&key)
    }

    pub(super) fn contains(&self, key: ParamKey) -> bool {
        self.values.contains_key(&key)
    }

    pub(super) fn keys(&self) -> impl Iterator<Item = &ParamKey> {
        self.values.keys()
    }

    pub(super) fn put(&mut self, key: ParamKey, state: ParamState) {
        self.values.insert(key, state);
    }

    pub(super) fn limits(&self, key: ParamKey) -> Option<&Limits> {
        self.limits.get(&key)
    }

    /// The parameters whose nodes returned `None` last, see [`Param::unused`].
    pub(super) fn unused(&self) -> &BTreeSet<ParamKey> {
        &self.unused
    }

    /// Notes whether the node defining `key` returned `None`; `true` if that
    /// is news.
    pub(super) fn set_unused(&mut self, key: ParamKey, unused: bool) -> bool {
        match unused {
            true => self.unused.insert(key),
            false => self.unused.remove(&key),
        }
    }

    /// The text entered for a parameter, if there is one.
    pub(super) fn text(&self, key: ParamKey) -> Option<String> {
        self.values.get(&key).and_then(|state| state.text.clone())
    }

    /// Whether the parameter has this text now.
    pub(super) fn has_text(&self, key: ParamKey, text: &Option<String>) -> bool {
        self.values.get(&key).is_some_and(|s| s.text == *text)
    }

    /// The texts of these parameters.
    pub(super) fn texts(&self, keys: &[ParamKey]) -> Vec<(ParamKey, Option<String>)> {
        keys.iter().map(|&key| (key, self.text(key))).collect()
    }

    /// Takes over what the server says, as a browser does.
    pub(super) fn replace(&mut self, params: &[Param]) {
        self.values = params.iter().map(|p| (p.key, p.state.clone())).collect();
        self.limits = params
            .iter()
            .filter_map(|p| Some((p.key, p.limits.clone()?)))
            .collect();
        self.unused = params.iter().filter(|p| p.unused).map(|p| p.key).collect();
    }

    /// Forgets all values, before switching to an unrelated graph.
    pub(super) fn clear(&mut self) {
        self.values.clear();
        self.limits.clear();
        self.unused.clear();
        self.recent.clear();
    }

    /// Everything about a parameter, for the snapshot; `pending` says whether
    /// the node defining it has no current result.
    pub(super) fn view(&self, graph: &Graph, key: ParamKey, pending: bool) -> Param {
        let limits = self.limits.get(&key);
        Param {
            key,
            state: self.values.get(&key).cloned().unwrap_or_default(),
            limits: limits.cloned(),
            pending,
            unused: self.unused.contains(&key),
            recent: self.recent_of(graph, key, limits),
        }
    }

    /// What functions get for a parameter, if it has a value. While what it is
    /// like is not known, as it was last, without checking the limits.
    pub(super) fn resolved(&self, graph: &Graph, key: ParamKey, pending: bool) -> Option<String> {
        let state = self.values.get(&key)?;
        value_of(graph, key, state, self.limits.get(&key), pending)
    }

    /// What the entered text stands for by what was last known.
    pub(super) fn last_resolved(&self, graph: &Graph, key: ParamKey) -> Option<String> {
        let state = self.values.get(&key)?;
        last_value(graph, key, state, self.limits.get(&key))
    }

    /// Takes what the node defining a parameter returned for it: the state is
    /// checked against it again, or follows the default. `false` if there is no
    /// such parameter.
    pub(super) fn define(&mut self, graph: &Graph, key: ParamKey, limits: Limits) -> bool {
        let news = self.limits.get(&key) != Some(&limits);
        self.limits.insert(key, limits);
        self.load_recent(graph, key);
        let Some(state) = self.values.get(&key) else {
            return false;
        };
        let new = if state.entered {
            let kind = graph.parameter_kind(key);
            let limits = self.limits.get(&key);
            kind.map(|kind| {
                let checked = checked(kind, limits, state.text.clone());
                // What is no longer allowed gives way to the default.
                let default = (news && checked.error.is_some())
                    .then(|| prefill(graph, key, limits))
                    .filter(|default| default.text.is_some());
                default.unwrap_or(checked)
            })
        } else {
            Some(prefill(graph, key, self.limits.get(&key)))
        };
        if let Some(new) = new {
            self.values.insert(key, new);
        }
        true
    }

    /// The state for `text` entered for a parameter, if it has one and differs.
    pub(super) fn changed_by(
        &self,
        graph: &Graph,
        key: ParamKey,
        text: Option<String>,
    ) -> Option<ParamState> {
        let kind = graph.parameter_kind(key)?;
        let old = self.values.get(&key)?;
        let new = checked(kind, self.limits.get(&key), text);
        (*old != new).then_some(new)
    }

    /// Enters `text` for a parameter: the state if it was there to be.
    pub(super) fn enter(&mut self, graph: &Graph, key: ParamKey, text: Option<String>) -> bool {
        let Some(kind) = graph.parameter_kind(key) else {
            return false;
        };
        if !self.values.contains_key(&key) {
            return false;
        }
        let new = checked(kind, self.limits.get(&key), text);
        self.values.insert(key, new);
        true
    }

    /// Gives every parameter the value it had before any was entered.
    pub(super) fn reset(&mut self, graph: &Graph, keys: &[ParamKey]) {
        for &key in keys {
            let state = prefill(graph, key, self.limits.get(&key));
            self.values.insert(key, state);
        }
    }

    /// What selecting these values enters.
    pub(super) fn entries(
        &self,
        graph: &Graph,
        targets: &[(String, ParamKey)],
        values: &[(String, select::CellValue)],
    ) -> Vec<(ParamKey, Option<String>)> {
        entries(graph, |key| self.limits.get(&key), targets, values)
    }

    /// What the parameters upstream of a node are.
    pub(super) fn run_params(&self, graph: &Graph, node: NodeId) -> Vec<RunParam> {
        let keys = graph.parameter_set(node);
        keys.iter()
            .map(|&key| RunParam {
                name: graph.parameter_label(key),
                value: self.text(key),
            })
            .collect()
    }

    /// The values of all parameters, to be kept across restarts.
    pub(super) fn saved_values(&self, graph: &Graph) -> Vec<SavedValue> {
        self.values
            .iter()
            .map(|(&key, state)| {
                let (label, ty) = identity(graph, key);
                let defined = graph.parameter_source(key).is_some();
                SavedValue {
                    label,
                    ty,
                    text: state.text.clone(),
                    entered: state.entered,
                    limits: self.limits.get(&key).filter(|_| defined).cloned(),
                }
            })
            .collect()
    }

    /// Takes what the nodes defining parameters said they are like, as saved,
    /// for those of which nothing is known: until they say it again. What
    /// follows the default follows that of the limits.
    pub(super) fn seed(&mut self, graph: &Graph, saved: &[SavedValue]) {
        let saved = by_identity(saved);
        let keys: Vec<ParamKey> = self.values.keys().copied().collect();
        for key in keys {
            let Some((_, Some(limits))) = saved.get(&identity(graph, key)) else {
                continue;
            };
            if graph.parameter_source(key).is_none() || self.limits.contains_key(&key) {
                continue;
            }
            self.limits.insert(key, limits.clone());
            self.load_recent(graph, key);
            if self.values.get(&key).is_some_and(|s| !s.entered) {
                let state = prefill(graph, key, self.limits.get(&key));
                self.values.insert(key, state);
            }
        }
    }

    /// Gives parameters the values they had, where label and type match.
    pub(super) fn release(&mut self, graph: &Graph, saved: &[SavedValue]) {
        let saved = by_identity(saved);
        let keys: Vec<ParamKey> = self.values.keys().copied().collect();
        for key in keys {
            let Some((old, limits)) = saved.get(&identity(graph, key)) else {
                continue;
            };
            if let Some(limits) = limits
                && graph.parameter_source(key).is_some()
            {
                self.limits.entry(key).or_insert_with(|| limits.clone());
                self.load_recent(graph, key);
            }
            let limits = self.limits.get(&key);
            if let Some(state) = restored(graph, key, limits, old.clone()) {
                self.values.insert(key, state);
            }
        }
    }

    /// Switches to the parameters of `graph`, which replaces `old`: values are
    /// kept for those with the same label and type, and those in `saved` take
    /// precedence over the current ones.
    pub(super) fn switch(&mut self, old_graph: &Graph, graph: &Graph, saved: &[SavedValue]) {
        let mut old: HashMap<(String, String), Remembered> = self
            .values
            .iter()
            .map(|(&key, state)| {
                let limits = self.limits.get(&key).cloned();
                (identity(old_graph, key), (state.clone(), limits))
            })
            .collect();
        for (identity, (state, limits)) in by_identity(saved) {
            let current = old.remove(&identity).and_then(|(_, limits)| limits);
            old.insert(identity, (state, limits.or(current)));
        }
        self.values.clear();
        self.limits.clear();
        // What the nodes return is found again.
        self.unused.clear();
        for key in graph.parameter_keys() {
            let (state, last) = old.remove(&identity(graph, key)).unzip();
            let limits = match key {
                _ if graph.parameter_source(key).is_some() => last.flatten(),
                ParamKey::Explicit { parameter } => graph
                    .parameter(parameter)
                    .map(|p| p.limits.clone())
                    .filter(|limits| !limits.is_empty()),
                ParamKey::Implicit { .. } => None,
            };
            let state = state
                .and_then(|s| restored(graph, key, limits.as_ref(), s))
                .unwrap_or_else(|| prefill(graph, key, limits.as_ref()));
            self.values.insert(key, state);
            if let Some(limits) = limits {
                self.limits.insert(key, limits);
            }
        }
    }

    /// Reads what the database has of every parameter.
    pub(super) fn load_all_recent(&mut self, graph: &Graph) {
        for key in graph.parameter_keys() {
            self.load_recent(graph, key);
        }
    }

    /// Gives where recent values are kept, of the graph which is about to be set.
    pub(super) fn set_store(&mut self, store: Option<Box<dyn RecentValues>>) {
        self.store = store;
    }

    /// What was used for a parameter limited to `limits` (which says how many
    /// values are kept, if any are), the latest first.
    pub(super) fn recent_of(
        &self,
        graph: &Graph,
        key: ParamKey,
        limits: Option<&Limits>,
    ) -> Vec<String> {
        let Some(keep) = limits.and_then(|l| l.keep_recent) else {
            return Vec::new();
        };
        let values = self.recent.get(&identity(graph, key));
        values.map_or_else(Vec::new, |v| {
            v.iter().take(keep as usize).cloned().collect()
        })
    }

    /// Reads what the database has of a parameter, if the root keeps values
    /// of it.
    pub(super) fn load_recent(&mut self, graph: &Graph, key: ParamKey) {
        let limits = self.limits.get(&key).cloned();
        self.load_recent_for(graph, key, limits.as_ref());
    }

    /// Reads what the database has of a parameter, if `limits` say that values
    /// of it are kept.
    pub(super) fn load_recent_for(
        &mut self,
        graph: &Graph,
        key: ParamKey,
        limits: Option<&Limits>,
    ) {
        if limits.and_then(|l| l.keep_recent).is_none() {
            return;
        }
        let (label, ty) = identity(graph, key);
        let Some(store) = &mut self.store else {
            return;
        };
        // Without it, what the engine has seen is all there is.
        if let Ok(values) = store.values(&label, &ty) {
            self.recent.insert((label, ty), values);
        }
    }

    /// Notes the value entered for a parameter in the root as used, if it is
    /// one which can be; `pending` says whether what it is like may be about
    /// to change.
    pub(super) fn remember(&mut self, graph: &Graph, key: ParamKey, pending: bool) {
        let Some(state) = self.values.get(&key).cloned() else {
            return;
        };
        let limits = self.limits.get(&key).cloned();
        self.remember_state(graph, key, &state, limits.as_ref(), pending);
    }

    /// Notes the value of `state` of a parameter limited to `limits` as used,
    /// if it is one which can be; `pending` says whether what it is like may be
    /// about to change.
    pub(super) fn remember_state(
        &mut self,
        graph: &Graph,
        key: ParamKey,
        state: &ParamState,
        limits: Option<&Limits>,
        pending: bool,
    ) {
        let Some(keep) = limits.and_then(|l| l.keep_recent) else {
            return;
        };
        // What it is like may be about to change: not known to be usable.
        if pending || state.error.is_some() {
            return;
        }
        let Some(value) = state.text.clone().filter(|v| !v.is_empty()) else {
            return;
        };
        let identity = identity(graph, key);
        recent::add(
            self.recent.entry(identity.clone()).or_default(),
            &value,
            keep,
        );
        if let Some(store) = &mut self.store
            && let Err(error) = store.used(&identity.0, &identity.1, &value, keep)
        {
            eprintln!("cannot keep the recent value of {}: {error}", identity.0);
        }
        // With what others added meanwhile.
        self.load_recent_for(graph, key, limits);
    }

    /// Removes a value from the recent ones of a parameter.
    pub(super) fn forget_recent(&mut self, graph: &Graph, key: ParamKey, value: &str) {
        let identity = identity(graph, key);
        if let Some(values) = self.recent.get_mut(&identity) {
            values.retain(|v| v != value);
        }
        if let Some(store) = &mut self.store
            && let Err(error) = store.forget(&identity.0, &identity.1, value)
        {
            eprintln!("cannot forget a recent value of {}: {error}", identity.0);
        }
    }
}

/// What functions get for a parameter in `state`, limited by `limits`, if it
/// has a value. While what it is like is not known (`pending`), as it was
/// last, without checking the limits.
pub(super) fn value_of(
    graph: &Graph,
    key: ParamKey,
    state: &ParamState,
    limits: Option<&Limits>,
    pending: bool,
) -> Option<String> {
    if !pending && state.error.is_some() {
        return None;
    }
    last_value(graph, key, state, limits)
}

/// What the text of `state` stands for by `limits`, what was last known.
pub(super) fn last_value(
    graph: &Graph,
    key: ParamKey,
    state: &ParamState,
    limits: Option<&Limits>,
) -> Option<String> {
    let text = state.text.as_deref()?;
    let kind = graph.parameter_kind(key)?;
    match limits {
        Some(limits) => limits.value(kind, text),
        // It might be one of choices which are not known yet.
        None if graph.parameter_source(key).is_some() => None,
        None => kind.parse(text).ok().map(|_| text.to_owned()),
    }
}

/// What selecting these values enters, with the limits `limits` says.
pub(super) fn entries<'a>(
    graph: &Graph,
    limits: impl Fn(ParamKey) -> Option<&'a Limits>,
    targets: &[(String, ParamKey)],
    values: &[(String, select::CellValue)],
) -> Vec<(ParamKey, Option<String>)> {
    let entry = |(column, key): &(String, ParamKey)| {
        let (_, value) = values.iter().find(|(c, _)| c == column)?;
        let kind = graph.parameter_kind(*key)?;
        let text = select::entry(kind, limits(*key), value);
        Some((*key, text))
    };
    targets.iter().filter_map(entry).collect()
}

/// What makes a parameter "the same" across reloads.
pub(super) fn identity(graph: &Graph, key: ParamKey) -> (String, String) {
    (
        graph.parameter_label(key),
        graph.parameter_type(key).to_owned(),
    )
}

/// The state a parameter had, and what it was like.
pub(super) type Remembered = (ParamState, Option<Limits>);

pub(super) fn by_identity(saved: &[SavedValue]) -> HashMap<(String, String), Remembered> {
    saved
        .iter()
        .map(|s| {
            let state = ParamState {
                text: s.text.clone(),
                error: None,
                entered: s.entered,
            };
            ((s.label.clone(), s.ty.clone()), (state, s.limits.clone()))
        })
        .collect()
}

/// An earlier state of a parameter, for `key` in `graph`; `None` if it no longer
/// applies: it was the default, or the choices have changed.
pub(super) fn restored(
    graph: &Graph,
    key: ParamKey,
    limits: Option<&Limits>,
    old: ParamState,
) -> Option<ParamState> {
    if !old.entered {
        return None;
    }
    let Some(kind) = graph.parameter_kind(key) else {
        return Some(old);
    };
    // Of a parameter a node defines, the choices are still to come.
    let fixed = graph.parameter_source(key).is_none()
        && (matches!(kind, Kind::Choice(_)) || limits.is_some_and(|l| l.choices.is_some()));
    // Checked again: whether text is valid is not stored.
    let state = checked(kind, limits, old.text);
    (!fixed || state.error.is_none()).then_some(state)
}

/// The state for text the user entered.
pub(super) fn checked(kind: Kind<'_>, limits: Option<&Limits>, text: Option<String>) -> ParamState {
    let chosen = matches!(kind, Kind::Choice(_)) || limits.is_some_and(|l| l.choices.is_some());
    // An empty field is unset, except where the empty text is a value.
    let text = text.filter(|t| match kind {
        Kind::Value(ty) => chosen || ty.takes_empty() || !t.trim().is_empty(),
        Kind::Choice(_) => true,
    });
    let error = text.as_deref().and_then(|t| match limits {
        Some(limits) => limits.parse(kind, t).err(),
        None => kind.parse(t).err(),
    });
    ParamState {
        text,
        error,
        entered: true,
    }
}

/// The state until a value is entered: the default of the parameter, else the
/// Python default if all inputs with one agree.
pub(super) fn prefill(graph: &Graph, key: ParamKey, limits: Option<&Limits>) -> ParamState {
    let state = |text| ParamState {
        text,
        error: None,
        entered: false,
    };
    let Some(kind) = graph.parameter_kind(key) else {
        return state(None);
    };
    // What chooses among branches starts with the first.
    if let ParamKey::Implicit { node, input } = key
        && let Some(Binding::Conditional(c)) = graph
            .node(node)
            .and_then(|n| n.inputs.get(input))
            .map(|i| &i.binding)
        && c.selects_itself()
    {
        return state(c.branches.first().map(|b| b.label.clone()));
    }
    if let Some(default) = limits.and_then(|l| l.default.clone()) {
        return state(Some(default));
    }
    let mut defaults = graph
        .parameter_inputs(key)
        .filter_map(|(n, i)| graph.nodes()[n.0].inputs[i].default.as_ref())
        .map(|d| d.text.as_deref());
    let Some(Some(first)) = defaults.next() else {
        return state(None);
    };
    if !defaults.all(|d| d == Some(first)) {
        return state(None);
    }
    let text = match (limits, kind) {
        (Some(limits), Kind::Value(ty)) => limits
            .entry(ty, first)
            .filter(|text| limits.parse(kind, text).is_ok()),
        _ => kind.parse(first).is_ok().then(|| first.to_owned()),
    };
    state(text)
}
