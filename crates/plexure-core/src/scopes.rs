//! Scopes: named sets of values of parameters, in a tree with several
//! top-level scopes, like directories of files named after the parameters. A
//! value is found by looking from a scope upward until one sets it; past the
//! top it is the parameter's default. The session keeps a tree per file and
//! makes a context of the engine of each scope (see `engine.rs`), below that
//! of its parent, the top-level ones below the root, which so sets nothing:
//! the tree of scopes is that of contexts, and the engine looks values up.
//!
//! Values are kept by the identity of their parameters (label and type), as
//! saved values are, so that they outlive reloads and parameters which are
//! gone for a while. While a graph is loaded the engine has the values of its
//! parameters (rows selected and plots set them there too): [`ScopeTree::pull`]
//! takes them back, [`ScopeTree::apply`] makes the engine's contexts what the
//! tree says.
//!
//! The top-level scope [`DEFAULT_SCOPE`] is made when a file is loaded
//! without one ([`ScopeTree::ensure_default`]); it is the main scope
//! ([`ScopeTree::main_scope`]) and so the main context of the engine (see
//! `Engine::set_main`), which computes every node not on demand, as the root
//! did when it had the values. It stays the main scope when it is renamed or
//! moved, and is not any more when it is deleted (nothing then computes what
//! nobody has in view, until a scope named [`DEFAULT_SCOPE`] is ensured
//! again, e.g. by the command line, or the file is loaded again).
//!
//! A client of a session names a scope by the id of its context
//! ([`ScopeTree::context`]), wherever it names a context.

use crate::engine::{ContextId, Engine, Priority, ROOT};
use crate::graph::ParamKey;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// What tells scopes apart: never given to another one of the same tree.
pub type ScopeId = u32;

/// What a parameter is across reloads: its label and type.
pub type Identity = (String, String);

/// The name of the top-level scope made when there is none of that name.
pub const DEFAULT_SCOPE: &str = "Default";

/// The context of scope `id` is this plus `id`; contexts of clients are
/// below, those a session makes itself from
/// [`crate::FIRST_SESSION_CONTEXT`] on.
pub const FIRST_SCOPE_CONTEXT: ContextId = 1 << 30;

/// The main context while there is no main scope: one which is never made,
/// so that the root, which has no values, computes nothing.
pub const NO_MAIN: ContextId = crate::FIRST_SESSION_CONTEXT - 1;

/// A named set of values below its parent, or at the top.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Scope {
    pub id: ScopeId,
    /// Unique among its siblings; neither empty nor with a `/`.
    pub name: String,
    /// `None` at the top.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent: Option<ScopeId>,
    /// The values it sets, as text. `None` is "no value", which is set here
    /// as much as any other: a parameter it does not set is not there.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub values: Vec<(Identity, Option<String>)>,
    /// The nodes debug display is on for here, by name: in this scope and in
    /// everything below it (see [`ScopeTree::debugged`]).
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub debug: BTreeSet<String>,
}

impl Scope {
    /// What the scope sets for a parameter: `None` if it does not set it,
    /// `Some(None)` if it sets it to no value.
    pub fn value(&self, identity: &Identity) -> Option<&Option<String>> {
        let found = self.values.iter().find(|(i, _)| i == identity);
        found.map(|(_, text)| text)
    }
}

/// The scopes of a file as a session keeps them in its database of results.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct SavedScopes {
    /// The id the next scope gets, which no scope that was deleted had.
    pub next: ScopeId,
    /// Each after its parent.
    pub scopes: Vec<Scope>,
}

/// The scopes of a file.
#[derive(Debug, Default)]
pub struct ScopeTree {
    scopes: BTreeMap<ScopeId, Scope>,
    /// The id the next scope gets.
    next: ScopeId,
    /// The scope the engine computes everything not on demand in.
    main: Option<ScopeId>,
    /// The contexts [`Self::apply`] made, to drop those of scopes which are
    /// gone.
    applied: BTreeSet<ContextId>,
}

impl ScopeTree {
    /// A tree of `scopes` (as kept), less those whose parent is not there or
    /// which would be below themselves.
    pub fn from_scopes(scopes: Vec<Scope>) -> Self {
        let mut tree = Self::default();
        let mut left = scopes;
        // Parents first; what never finds its parent is dropped.
        loop {
            let before = left.len();
            let (ready, rest): (Vec<Scope>, Vec<Scope>) = left
                .into_iter()
                .partition(|s| s.parent.is_none_or(|p| tree.scopes.contains_key(&p)));
            for scope in ready {
                if !tree.scopes.contains_key(&scope.id) {
                    tree.next = tree.next.max(scope.id.saturating_add(1));
                    tree.scopes.insert(scope.id, scope);
                }
            }
            left = rest;
            if left.len() == before || left.is_empty() {
                break;
            }
        }
        tree
    }

    /// A tree as [`Self::saved`] kept it.
    pub fn from_saved(saved: SavedScopes) -> Self {
        let mut tree = Self::from_scopes(saved.scopes);
        tree.next = tree.next.max(saved.next);
        tree
    }

    /// What to keep of the tree: its scopes with their values, and the ids
    /// not to give again.
    pub fn saved(&self) -> SavedScopes {
        SavedScopes {
            next: self.next,
            scopes: self.scopes().into_iter().cloned().collect(),
        }
    }

    /// The scope `id`, if there is one.
    pub fn get(&self, id: ScopeId) -> Option<&Scope> {
        self.scopes.get(&id)
    }

    /// Whether there is no scope at all.
    pub fn is_empty(&self) -> bool {
        self.scopes.is_empty()
    }

    /// All scopes, each after its parent, siblings by name.
    pub fn scopes(&self) -> Vec<&Scope> {
        let mut order = Vec::new();
        self.add_below(None, &mut order);
        order
    }

    /// Adds the scopes below `parent` to `order`, depth first.
    fn add_below<'a>(&'a self, parent: Option<ScopeId>, order: &mut Vec<&'a Scope>) {
        for scope in self.children(parent) {
            order.push(scope);
            self.add_below(Some(scope.id), order);
        }
    }

    /// The scopes right below `parent` (`None`: the top-level ones), by name.
    pub fn children(&self, parent: Option<ScopeId>) -> Vec<&Scope> {
        let mut found: Vec<&Scope> = self
            .scopes
            .values()
            .filter(|s| s.parent == parent)
            .collect();
        found.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        found
    }

    /// The child of `parent` named `name`, if there is one.
    fn child(&self, parent: Option<ScopeId>, name: &str) -> Option<ScopeId> {
        let found = self
            .scopes
            .values()
            .find(|s| s.parent == parent && s.name == name);
        found.map(|s| s.id)
    }

    /// Whether `id` is `ancestor` or below it.
    pub fn is_within(&self, id: ScopeId, ancestor: ScopeId) -> bool {
        let mut at = Some(id);
        while let Some(current) = at {
            if current == ancestor {
                return true;
            }
            at = self.scopes.get(&current).and_then(|s| s.parent);
        }
        false
    }

    /// Makes a scope named `name` below `parent` (`None`: at the top), which
    /// sets nothing; its id.
    pub fn create(&mut self, parent: Option<ScopeId>, name: &str) -> Result<ScopeId, String> {
        let name = checked_name(name)?;
        if let Some(parent) = parent
            && !self.scopes.contains_key(&parent)
        {
            return Err(format!("there is no scope {parent}"));
        }
        self.check_free(parent, &name, None)?;
        let id = self.next;
        if FIRST_SCOPE_CONTEXT
            .checked_add(id)
            .is_none_or(|c| c >= NO_MAIN)
        {
            return Err("there are too many scopes".into());
        }
        self.next += 1;
        let scope = Scope {
            id,
            name,
            parent,
            values: Vec::new(),
            debug: BTreeSet::new(),
        };
        self.scopes.insert(id, scope);
        Ok(id)
    }

    /// Gives scope `id` another name.
    pub fn rename(&mut self, id: ScopeId, name: &str) -> Result<(), String> {
        let name = checked_name(name)?;
        let parent = self.found(id)?.parent;
        self.check_free(parent, &name, Some(id))?;
        self.scopes.get_mut(&id).expect("the scope").name = name;
        Ok(())
    }

    /// Moves scope `id`, with what is below it, below `parent` (`None`: to
    /// the top). Refused below itself, or next to a sibling of the same name.
    pub fn move_to(&mut self, id: ScopeId, parent: Option<ScopeId>) -> Result<(), String> {
        let name = self.found(id)?.name.clone();
        if let Some(parent) = parent {
            self.found(parent)?;
            if self.is_within(parent, id) {
                let path = self.path(id).unwrap_or_default();
                return Err(format!("`{path}` cannot be moved below itself"));
            }
        }
        self.check_free(parent, &name, Some(id))?;
        self.scopes.get_mut(&id).expect("the scope").parent = parent;
        Ok(())
    }

    /// Deletes scope `id`: what was below it, scopes (and tabs, which are not
    /// in the tree), moves up to its parent; one with the name of a sibling
    /// there is renamed (`name (2)`). Refused while jobs use it: `jobs` are
    /// their titles.
    pub fn delete(&mut self, id: ScopeId, jobs: &[String]) -> Result<(), String> {
        let parent = self.found(id)?.parent;
        if !jobs.is_empty() {
            let path = self.path(id).unwrap_or_default();
            let jobs = jobs.iter().map(|j| format!("`{j}`")).collect::<Vec<_>>();
            return Err(format!(
                "`{path}` is used by the jobs {}: delete them or give them another scope first",
                jobs.join(", ")
            ));
        }
        self.scopes.remove(&id);
        if self.main == Some(id) {
            self.main = None;
        }
        let children: Vec<ScopeId> = self
            .scopes
            .values()
            .filter(|s| s.parent == Some(id))
            .map(|s| s.id)
            .collect();
        for child in children {
            let name = self.scopes[&child].name.clone();
            let name = self.free_name(parent, &name, child);
            let scope = self.scopes.get_mut(&child).expect("the scope");
            scope.parent = parent;
            scope.name = name;
        }
        Ok(())
    }

    /// `name`, or `name (2)`, `name (3)`… : the first which no sibling of
    /// `id` below `parent` has.
    fn free_name(&self, parent: Option<ScopeId>, name: &str, id: ScopeId) -> String {
        let taken = |name: &str| self.child(parent, name).is_some_and(|other| other != id);
        if !taken(name) {
            return name.to_owned();
        }
        (2..)
            .map(|n| format!("{name} ({n})"))
            .find(|name| !taken(name))
            .expect("a free name")
    }

    /// The path of scope `id`, as `/parent/child`.
    pub fn path(&self, id: ScopeId) -> Option<String> {
        let mut names = Vec::new();
        let mut at = Some(id);
        while let Some(current) = at {
            let scope = self.scopes.get(&current)?;
            names.push(scope.name.as_str());
            at = scope.parent;
        }
        names.reverse();
        Some(format!("/{}", names.join("/")))
    }

    /// The scope a path names: `/parent/child`, or `parent/child`, which is
    /// the same (paths start at the top).
    pub fn resolve(&self, path: &str) -> Option<ScopeId> {
        let mut at = None;
        for name in segments(path) {
            at = Some(self.child(at, name)?);
        }
        at
    }

    /// The scope a path names, made (with those above it) if it is not there.
    pub fn ensure(&mut self, path: &str) -> Result<ScopeId, String> {
        let mut at = None;
        let mut any = false;
        for name in segments(path) {
            any = true;
            at = Some(match self.child(at, name) {
                Some(id) => id,
                None => self.create(at, name)?,
            });
        }
        match (at, any) {
            (Some(id), true) => Ok(id),
            _ => Err("a scope has a name".into()),
        }
    }

    /// The top-level scope [`DEFAULT_SCOPE`], if there is one.
    pub fn default_scope(&self) -> Option<ScopeId> {
        self.child(None, DEFAULT_SCOPE)
    }

    /// The top-level scope [`DEFAULT_SCOPE`], made if there is none. If there
    /// is no main scope it becomes it.
    pub fn ensure_default(&mut self) -> ScopeId {
        let id = match self.default_scope() {
            Some(id) => id,
            None => self.create(None, DEFAULT_SCOPE).expect("a free name"),
        };
        self.main.get_or_insert(id);
        id
    }

    /// The scope the engine computes everything not on demand in, if there
    /// is one (see [`Self::ensure_default`]).
    pub fn main_scope(&self) -> Option<ScopeId> {
        self.main
    }

    /// The main scope, made (see [`Self::ensure_default`]) if there is none:
    /// where the command line puts values without saying a scope.
    pub fn ensure_main(&mut self) -> ScopeId {
        match self.main {
            Some(id) => id,
            None => self.ensure_default(),
        }
    }

    /// Where the value of a parameter is found from scope `id` up: the scope
    /// which sets it, with what it sets (`None`: no value). `None` past the
    /// top, where the parameter has its default.
    pub fn lookup(&self, id: ScopeId, identity: &Identity) -> Option<(ScopeId, &Option<String>)> {
        let mut at = Some(id);
        while let Some(current) = at {
            let scope = self.scopes.get(&current)?;
            if let Some(text) = scope.value(identity) {
                return Some((current, text));
            }
            at = scope.parent;
        }
        None
    }

    /// The values in effect in scope `id`: for every parameter some scope from
    /// it up sets, what the nearest one sets (`None`: no value), by identity.
    /// What no scope sets has its default and is not listed.
    pub fn effective(&self, id: ScopeId) -> Vec<(Identity, Option<String>)> {
        let mut found: BTreeMap<Identity, Option<String>> = BTreeMap::new();
        let mut at = Some(id);
        while let Some(scope) = at.and_then(|id| self.scopes.get(&id)) {
            for (identity, text) in &scope.values {
                found.entry(identity.clone()).or_insert_with(|| text.clone());
            }
            at = scope.parent;
        }
        found.into_iter().collect()
    }

    /// Sets a value in scope `id` (`None`: no value, which it then has whatever
    /// is above).
    pub fn set_value(
        &mut self,
        id: ScopeId,
        identity: Identity,
        text: Option<String>,
    ) -> Result<(), String> {
        let scope = self.found_mut(id)?;
        match scope.values.iter_mut().find(|(i, _)| *i == identity) {
            Some((_, old)) => *old = text,
            None => scope.values.push((identity, text)),
        }
        Ok(())
    }

    /// Has scope `id` take the value of a parameter from above again.
    pub fn unset_value(&mut self, id: ScopeId, identity: &Identity) -> Result<(), String> {
        let scope = self.found_mut(id)?;
        scope.values.retain(|(i, _)| i != identity);
        Ok(())
    }

    /// Turns debug display on or off for the node called `node`, in scope `id`
    /// and everything below it.
    pub fn set_debug(&mut self, id: ScopeId, node: &str, on: bool) -> Result<(), String> {
        let scope = self.found_mut(id)?;
        match on {
            true => scope.debug.insert(node.to_owned()),
            false => scope.debug.remove(node),
        };
        Ok(())
    }

    /// The nodes debug display is on for in scope `id`: those it names itself
    /// and those the scopes above it do.
    pub fn debugged(&self, id: ScopeId) -> BTreeSet<String> {
        let mut names = BTreeSet::new();
        let mut at = Some(id);
        // Not forever, were the tree to have a loop.
        for _ in 0..=self.scopes.len() {
            let Some(scope) = at.and_then(|id| self.scopes.get(&id)) else {
                break;
            };
            names.extend(scope.debug.iter().cloned());
            at = scope.parent;
        }
        names
    }

    /// The nodes debug display is on for in the context `context` of the
    /// engine, which is that of a scope or below one: the set of the scope it
    /// is, or of the closest scope above it. Empty for the contexts the session
    /// makes for jobs, and for any other which has no scope above it.
    pub fn debugged_in(&self, engine: &Engine, context: ContextId) -> BTreeSet<String> {
        let mut at = context;
        for _ in 0..=engine.context_ids().len() {
            if at >= crate::FIRST_SESSION_CONTEXT {
                return BTreeSet::new();
            }
            if let Some(scope) = self.scope_of(at) {
                return self.debugged(scope);
            }
            match engine.context_parent(at) {
                Some(parent) => at = parent,
                None => break,
            }
        }
        BTreeSet::new()
    }

    /// Tells the engine which nodes keep what they display in each of its
    /// contexts: the scopes and the contexts of clients below them (the
    /// main scope's among them, but not the root's, which is dormant; the
    /// session's own contexts have none).
    pub fn apply_debug(&self, engine: &mut Engine) {
        for context in engine.context_ids() {
            if context == ROOT || context >= crate::FIRST_SESSION_CONTEXT {
                continue;
            }
            let names = self.debugged_in(engine, context);
            engine.set_debug_in(context, &names);
        }
    }

    /// The engine's context of scope `id`.
    pub fn context(id: ScopeId) -> ContextId {
        FIRST_SCOPE_CONTEXT.saturating_add(id)
    }

    /// The scopes as a UI sees them: each with what its context has in the
    /// engine, parents first, siblings by name.
    pub fn snapshots(&self, engine: &Engine) -> Vec<crate::state::ScopeSnapshot> {
        let main = self.main_scope();
        let snapshot = |scope: &Scope| {
            let context = Self::context(scope.id);
            let values = engine.context_values(context).into_iter().flatten();
            crate::state::ScopeSnapshot {
                id: scope.id,
                context,
                name: scope.name.clone(),
                parent: scope.parent,
                path: self.path(scope.id).unwrap_or_default(),
                main: main == Some(scope.id),
                values: values.map(|(&key, text)| (key, text.clone())).collect(),
                params: engine.params_in(context).unwrap_or_default(),
                nodes: engine.node_states_in(context).unwrap_or_default(),
                cached: engine.cached_in(context),
                selected: engine.selected_in(context).to_vec(),
                debug: scope.debug.clone(),
                debugged: self.debugged(scope.id),
                displays: engine.displays_in(context),
            }
        };
        self.scopes().into_iter().map(snapshot).collect()
    }

    /// The scope whose context `context` is, if there is one.
    pub fn scope_of(&self, context: ContextId) -> Option<ScopeId> {
        let id = context.checked_sub(FIRST_SCOPE_CONTEXT)?;
        self.scopes.contains_key(&id).then_some(id)
    }

    /// Makes the contexts of the engine what the tree says: one per scope,
    /// below that of its parent (the top-level ones below the root), with the
    /// values of the parameters the graph has; drops those of scopes which are
    /// gone, with what is below them (other contexts below are to be moved
    /// before). The scope [`DEFAULT_SCOPE`] is the main context (see
    /// `Engine::set_main`). Returns what could not be done.
    pub fn apply(&mut self, engine: &mut Engine) -> Vec<String> {
        let keys: HashMap<Identity, ParamKey> = engine
            .graph()
            .parameter_keys()
            .into_iter()
            .map(|key| (engine.parameter_identity(key), key))
            .collect();
        // Before the contexts are made: the root is not to compute meanwhile.
        engine.set_main(self.main_context());
        let mut problems = Vec::new();
        let mut made = BTreeSet::new();
        // Parents first, as the tree is now: a scope moved below one which was
        // below it finds that one moved already.
        type Values = BTreeMap<ParamKey, Option<String>>;
        let order: Vec<(ScopeId, Option<ScopeId>, Values)> = self
            .scopes()
            .into_iter()
            .map(|scope| {
                // A value one of whose choices is gone is dropped, as before.
                let values = scope.values.iter().filter_map(|(identity, text)| {
                    let key = *keys.get(identity)?;
                    engine.fits(key, text).then(|| (key, text.clone()))
                });
                (scope.id, scope.parent, values.collect())
            })
            .collect();
        for (id, parent, values) in order {
            let context = Self::context(id);
            let parent = parent.map_or(ROOT, Self::context);
            let set = engine.set_context(
                context,
                parent,
                values,
                Priority::Foreground,
                BTreeSet::new(),
            );
            match set {
                Ok(()) => {
                    made.insert(context);
                }
                Err(why) => problems.push(format!(
                    "cannot make the scope `{}`: {why}",
                    self.path(id).unwrap_or_default()
                )),
            }
        }
        for gone in self.applied.difference(&made) {
            engine.drop_context(*gone);
        }
        self.applied = made;
        problems
    }

    /// The context of the main scope, if there is one: the main context of
    /// the engine (see `Engine::set_main`); [`NO_MAIN`] if not.
    pub fn main_context(&self) -> ContextId {
        self.main.map_or(NO_MAIN, Self::context)
    }

    /// Takes the values the engine has in the contexts of the scopes: those of
    /// the parameters of its graph. The values of other parameters stay.
    pub fn pull(&mut self, engine: &Engine) {
        let known: BTreeSet<Identity> = engine
            .graph()
            .parameter_keys()
            .into_iter()
            .map(|key| engine.parameter_identity(key))
            .collect();
        for scope in self.scopes.values_mut() {
            let Some(values) = engine.context_values(Self::context(scope.id)) else {
                continue;
            };
            let mut found: BTreeMap<Identity, Option<String>> = scope
                .values
                .drain(..)
                .filter(|(identity, _)| !known.contains(identity))
                .collect();
            for (&key, text) in values {
                found.insert(engine.parameter_identity(key), text.clone());
            }
            scope.values = found.into_iter().collect();
        }
    }

    fn found(&self, id: ScopeId) -> Result<&Scope, String> {
        self.scopes
            .get(&id)
            .ok_or_else(|| format!("there is no scope {id}"))
    }

    fn found_mut(&mut self, id: ScopeId) -> Result<&mut Scope, String> {
        self.scopes
            .get_mut(&id)
            .ok_or_else(|| format!("there is no scope {id}"))
    }

    /// Whether `name` is free below `parent`, but for scope `except`.
    fn check_free(
        &self,
        parent: Option<ScopeId>,
        name: &str,
        except: Option<ScopeId>,
    ) -> Result<(), String> {
        match self.child(parent, name) {
            Some(other) if Some(other) != except => {
                let path = self.path(other).unwrap_or_default();
                Err(format!("there is a scope `{path}` already"))
            }
            _ => Ok(()),
        }
    }
}

/// The names of a path, which `/` separates.
fn segments(path: &str) -> impl Iterator<Item = &str> {
    path.split('/').map(str::trim).filter(|s| !s.is_empty())
}

/// `name` as a scope is called, if it can be.
fn checked_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("a scope has a name".into());
    }
    if name.contains('/') {
        return Err(format!("`{name}`: a name of a scope has no `/`"));
    }
    Ok(name.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::NodeState;
    use crate::graph::{Binding, GraphBuilder, Input};
    use crate::protocol::{Output, Request};

    fn identity(label: &str) -> Identity {
        (label.into(), "int".into())
    }

    fn text(text: &str) -> Option<String> {
        Some(text.into())
    }

    /// `/Default/tuning` and `/Sweep`.
    fn tree() -> (ScopeTree, ScopeId, ScopeId, ScopeId) {
        let mut tree = ScopeTree::default();
        let default = tree.ensure_default();
        let tuning = tree.create(Some(default), "tuning").unwrap();
        let sweep = tree.create(None, "Sweep").unwrap();
        (tree, default, tuning, sweep)
    }

    #[test]
    fn values_are_looked_up_from_below() {
        let (mut tree, default, tuning, sweep) = tree();
        let method = identity("method");
        let step = identity("step");
        tree.set_value(default, method.clone(), text("fft"))
            .unwrap();
        tree.set_value(tuning, step.clone(), text("0.1")).unwrap();
        tree.set_value(sweep, method.clone(), text("exact"))
            .unwrap();
        assert_eq!(tree.lookup(tuning, &method), Some((default, &text("fft"))));
        assert_eq!(tree.lookup(tuning, &step), Some((tuning, &text("0.1"))));
        assert_eq!(tree.lookup(sweep, &method), Some((sweep, &text("exact"))));
        // Past the top: the default.
        assert_eq!(tree.lookup(sweep, &step), None);

        // No value is set as much as a value.
        tree.set_value(tuning, method.clone(), None).unwrap();
        assert_eq!(tree.lookup(tuning, &method), Some((tuning, &None)));
        tree.unset_value(tuning, &method).unwrap();
        assert_eq!(tree.lookup(tuning, &method), Some((default, &text("fft"))));
        assert!(tree.set_value(99, method, None).is_err());
    }

    #[test]
    fn paths_start_at_the_top() {
        let (mut tree, default, tuning, sweep) = tree();
        assert_eq!(tree.path(tuning).as_deref(), Some("/Default/tuning"));
        assert_eq!(tree.path(sweep).as_deref(), Some("/Sweep"));
        assert_eq!(tree.resolve("/Default/tuning"), Some(tuning));
        assert_eq!(tree.resolve("Default/tuning"), Some(tuning));
        assert_eq!(tree.resolve("/Default/"), Some(default));
        assert_eq!(tree.resolve("/tuning"), None);
        assert_eq!(tree.resolve("/"), None);
        // Made where missing.
        let deep = tree.ensure("Sweep/fine/finer").unwrap();
        assert_eq!(tree.path(deep).as_deref(), Some("/Sweep/fine/finer"));
        assert_eq!(tree.ensure("/Sweep"), Ok(sweep));
        assert!(tree.ensure("/").is_err());
        let order: Vec<String> = tree
            .scopes()
            .iter()
            .map(|s| tree.path(s.id).unwrap())
            .collect();
        assert_eq!(
            order,
            [
                "/Default",
                "/Default/tuning",
                "/Sweep",
                "/Sweep/fine",
                "/Sweep/fine/finer"
            ]
        );
    }

    #[test]
    fn scopes_are_renamed_and_moved_unless_names_clash_or_they_would_be_below_themselves() {
        let (mut tree, default, tuning, sweep) = tree();
        let fine = tree.create(Some(sweep), "tuning").unwrap();
        assert!(tree.create(Some(sweep), "tuning").is_err());
        assert!(tree.create(None, "a/b").is_err());
        assert!(tree.create(None, " ").is_err());
        assert!(tree.create(Some(42), "x").is_err());
        // Next to a sibling of the same name.
        assert!(tree.move_to(fine, Some(default)).is_err());
        assert!(tree.rename(sweep, "Default").is_err());
        tree.rename(fine, "fine").unwrap();
        assert_eq!(tree.path(fine).as_deref(), Some("/Sweep/fine"));
        // Below itself.
        assert!(tree.move_to(sweep, Some(fine)).is_err());
        assert!(tree.move_to(sweep, Some(sweep)).is_err());
        tree.move_to(fine, Some(tuning)).unwrap();
        assert_eq!(tree.path(fine).as_deref(), Some("/Default/tuning/fine"));
        tree.move_to(tuning, None).unwrap();
        assert_eq!(tree.path(fine).as_deref(), Some("/tuning/fine"));
        // Its own name is no clash.
        tree.rename(tuning, "tuning").unwrap();
    }

    #[test]
    fn deleting_moves_what_was_below_up_unless_a_job_uses_it() {
        let (mut tree, default, tuning, _) = tree();
        let fine = tree.create(Some(tuning), "fine").unwrap();
        let other = tree.create(Some(default), "fine").unwrap();
        let used = tree.delete(tuning, &["sweep".to_owned()]);
        assert!(used.unwrap_err().contains("`sweep`"));
        tree.delete(tuning, &[]).unwrap();
        assert!(tree.get(tuning).is_none());
        assert_eq!(tree.get(fine).unwrap().parent, Some(default));
        // Its name was taken there.
        assert_eq!(tree.path(fine).as_deref(), Some("/Default/fine (2)"));
        assert_eq!(tree.path(other).as_deref(), Some("/Default/fine"));
        tree.delete(default, &[]).unwrap();
        assert_eq!(tree.path(fine).as_deref(), Some("/fine (2)"));
        assert!(tree.delete(default, &[]).is_err());
    }

    #[test]
    fn there_is_one_default_scope_and_ids_are_not_given_again() {
        let mut tree = ScopeTree::default();
        assert_eq!(tree.default_scope(), None);
        let default = tree.ensure_default();
        assert_eq!(tree.ensure_default(), default);
        assert_eq!(tree.path(default).as_deref(), Some("/Default"));
        // Below another one it is not the default.
        tree.rename(default, "Old").unwrap();
        let other = tree.create(Some(default), DEFAULT_SCOPE).unwrap();
        let again = tree.ensure_default();
        assert!(again != default && again != other);
        tree.delete(again, &[]).unwrap();
        let last = tree.create(None, "last").unwrap();
        assert!(last > again);

        // As kept: what has no parent is dropped, and ids go on after the
        // last.
        let kept: Vec<Scope> = tree.scopes().into_iter().cloned().collect();
        let mut orphan = kept[0].clone();
        orphan.id = 50;
        orphan.parent = Some(49);
        let mut again = ScopeTree::from_scopes([kept, vec![orphan]].concat());
        assert_eq!(again.scopes().len(), 3);
        assert!(again.get(50).is_none());
        assert!(again.create(None, "new").unwrap() > last);
    }

    #[test]
    fn the_main_scope_is_the_one_made_at_load_whatever_happens_to_its_name() {
        let mut tree = ScopeTree::default();
        assert_eq!(tree.main_scope(), None);
        assert_eq!(tree.main_context(), NO_MAIN);
        let default = tree.ensure_default();
        assert_eq!(tree.main_scope(), Some(default));
        assert_eq!(tree.main_context(), ScopeTree::context(default));
        // Renamed or moved, it is the main one still.
        let other = tree.create(None, "Other").unwrap();
        tree.rename(default, "Main").unwrap();
        tree.move_to(default, Some(other)).unwrap();
        assert_eq!(tree.main_scope(), Some(default));
        assert_eq!(tree.ensure_main(), default);
        // A new `Default` is not the main scope while there is one.
        let again = tree.ensure_default();
        assert!(again != default);
        assert_eq!(tree.main_scope(), Some(default));
        // Deleted, nothing is, until it is ensured again.
        tree.delete(default, &[]).unwrap();
        assert_eq!(tree.main_scope(), None);
        assert_eq!(tree.ensure_main(), again);
        assert_eq!(tree.main_scope(), Some(again));
        tree.delete(again, &[]).unwrap();
        let fresh = tree.ensure_main();
        assert!(fresh != again);
        assert_eq!(tree.path(fresh).as_deref(), Some("/Default"));
    }

    #[test]
    fn the_tree_is_saved_with_the_ids_not_to_be_given_again() {
        let (mut tree, _, tuning, sweep) = tree();
        tree.set_value(tuning, identity("step"), text("0.1"))
            .unwrap();
        tree.delete(sweep, &[]).unwrap();
        let saved = tree.saved();
        let json = serde_json::to_string(&saved).unwrap();
        let mut back = ScopeTree::from_saved(serde_json::from_str(&json).unwrap());
        assert_eq!(back.saved(), saved);
        assert_eq!(back.main_scope(), None);
        assert_eq!(back.ensure_main(), tree.main_scope().unwrap());
        assert!(back.create(None, "new").unwrap() > sweep);
        assert_eq!(
            back.lookup(tuning, &identity("step")),
            Some((tuning, &text("0.1")))
        );
    }

    #[test]
    fn without_a_main_scope_the_root_computes_nothing() {
        let mut engine = Engine::default();
        engine.set_graph(graph(false));
        let (mut tree, default, _, _) = tree();
        let p = engine.parameter_identity(engine.graph().parameter_keys()[0]);
        tree.set_value(default, p, text("1")).unwrap();
        assert!(tree.apply(&mut engine).is_empty());
        let ran = runs(&mut engine);
        assert_eq!(ran.len(), 1);
        engine.done(ran[0].0, Output::default());
        tree.delete(default, &[]).unwrap();
        assert!(tree.apply(&mut engine).is_empty());
        assert_eq!(engine.main(), NO_MAIN);
        assert!(!engine.has_context(ScopeTree::context(default)));
        // The root has no values: nothing is run, nothing is given.
        engine.set_parameter(engine.graph().parameter_keys()[0], text("2"));
        assert!(runs(&mut engine).is_empty());
        assert_eq!(engine.params_in(ROOT).unwrap()[0].state.text, None);
    }

    fn input(name: &str) -> Input {
        Input {
            name: name.into(),
            ty: "int".into(),
            binding: Binding::Implicit,
            default: None,
            choices: None,
            transform: None,
            overrides: Vec::new(),
        }
    }

    /// `f(p)`, and with `extra` also `g(q)`.
    fn graph(extra: bool) -> crate::graph::Graph {
        let mut graph = GraphBuilder::new();
        graph.add_node("f", None, vec![input("p")], "int").unwrap();
        if extra {
            graph.add_node("g", None, vec![input("q")], "int").unwrap();
        }
        graph.build().unwrap()
    }

    fn runs(engine: &mut Engine) -> Vec<(u64, usize)> {
        let requests = engine.take_requests().into_iter();
        let runs = requests.filter_map(|r| match r {
            Request::Run { run, node, .. } => Some((run, node)),
            _ => None,
        });
        runs.collect()
    }

    #[test]
    fn the_engine_has_a_context_per_scope_and_computes_in_the_default_one() {
        let mut engine = Engine::default();
        engine.set_graph(graph(true));
        let (mut tree, default, tuning, sweep) = tree();
        let keys = engine.graph().parameter_keys();
        let (p, q) = (keys[0], keys[1]);
        let (p, q, key) = (
            engine.parameter_identity(p),
            engine.parameter_identity(q),
            q,
        );
        tree.set_value(default, p.clone(), text("1")).unwrap();
        tree.set_value(sweep, p.clone(), text("2")).unwrap();
        // Of a parameter which is not there: kept, not told.
        tree.set_value(sweep, identity("gone"), text("3")).unwrap();
        assert!(tree.apply(&mut engine).is_empty());
        let context = ScopeTree::context;
        assert_eq!(engine.main(), context(default));
        assert_eq!(
            engine.context_parent(context(tuning)),
            Some(context(default))
        );
        assert_eq!(engine.context_parent(context(sweep)), Some(ROOT));
        assert_eq!(engine.context_values(context(sweep)).unwrap().len(), 1);
        assert_eq!(tree.scope_of(context(sweep)), Some(sweep));
        assert_eq!(tree.scope_of(ROOT), None);
        // `/Default` computes `f`; `g` waits for `q`.
        let ran = runs(&mut engine);
        assert_eq!(ran.iter().map(|&(_, n)| n).collect::<Vec<_>>(), [0]);
        engine.done(ran[0].0, Output::default());
        assert!(matches!(engine.node_states()[0], NodeState::Done { .. }));
        assert_eq!(engine.params()[0].state.text, text("1"));
        // The root has nothing.
        assert_eq!(engine.params_in(ROOT).unwrap()[0].state.text, None);

        // What the engine set is taken back.
        engine.set_parameter(key, text("5"));
        tree.pull(&engine);
        assert_eq!(tree.lookup(tuning, &q), Some((default, &text("5"))));
        assert_eq!(
            tree.get(sweep).unwrap().value(&identity("gone")),
            Some(&text("3"))
        );

        // Moving and deleting follow.
        tree.move_to(sweep, Some(tuning)).unwrap();
        tree.delete(tuning, &[]).unwrap();
        assert!(tree.apply(&mut engine).is_empty());
        assert!(!engine.has_context(context(tuning)));
        assert_eq!(
            engine.context_parent(context(sweep)),
            Some(context(default))
        );

        // A reload drops the contexts, which are made again.
        tree.pull(&engine);
        engine.set_graph(graph(false));
        assert!(!engine.has_context(context(default)));
        assert!(tree.apply(&mut engine).is_empty());
        assert_eq!(engine.params()[0].state.text, text("1"));
        assert_eq!(
            engine.params_in(context(sweep)).unwrap()[0].state.text,
            text("2")
        );
        // What `g` was given is kept for when it is back.
        assert_eq!(tree.get(default).unwrap().value(&q), Some(&text("5")));
    }
}
