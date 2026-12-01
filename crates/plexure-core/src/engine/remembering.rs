//! The recent values of parameters with `keep_recent`: in the database if there
//! is one to use, and for as long as the engine does besides.

use super::{Engine, identity};
use crate::graph::ParamKey;
use crate::recent::{self, RecentValues};

impl Engine {
    /// Gives where recent values are kept, of the graph which is about to be set.
    pub fn set_recent_values(&mut self, store: Option<Box<dyn RecentValues>>) {
        self.recent_store = store;
    }

    /// How many values are kept of a parameter, if any are.
    fn keeps(&self, key: ParamKey) -> Option<u32> {
        self.limits.get(&key)?.keep_recent
    }

    /// What was used for a parameter, the latest first.
    pub(super) fn recent_of(&self, key: ParamKey) -> Vec<String> {
        let Some(keep) = self.keeps(key) else {
            return Vec::new();
        };
        let values = self.recent.get(&identity(&self.graph, key));
        values.map_or_else(Vec::new, |v| {
            v.iter().take(keep as usize).cloned().collect()
        })
    }

    /// Reads what the database has of a parameter.
    pub(super) fn load_recent(&mut self, key: ParamKey) {
        if self.keeps(key).is_none() {
            return;
        }
        let (label, ty) = identity(&self.graph, key);
        let Some(store) = &mut self.recent_store else {
            return;
        };
        // Without it, what the engine has seen is all there is.
        if let Ok(values) = store.values(&label, &ty) {
            self.recent.insert((label, ty), values);
        }
    }

    /// Notes the value entered for a parameter as used, if it is one which can be.
    pub(super) fn remember(&mut self, key: ParamKey) {
        let Some(keep) = self.keeps(key) else {
            return;
        };
        // What it is like may be about to change: not known to be usable.
        if self.pending(key) {
            return;
        }
        let Some(state) = self.params.get(&key).filter(|s| s.error.is_none()) else {
            return;
        };
        let Some(value) = state.text.clone().filter(|v| !v.is_empty()) else {
            return;
        };
        let identity = identity(&self.graph, key);
        recent::add(
            self.recent.entry(identity.clone()).or_default(),
            &value,
            keep,
        );
        if let Some(store) = &mut self.recent_store
            && let Err(error) = store.used(&identity.0, &identity.1, &value, keep)
        {
            eprintln!("cannot keep the recent value of {}: {error}", identity.0);
        }
        // With what others added meanwhile.
        self.load_recent(key);
    }

    /// Removes a value from the recent ones of a parameter.
    pub fn forget_recent(&mut self, key: ParamKey, value: &str) {
        if self.keeps(key).is_none() {
            return;
        }
        let identity = identity(&self.graph, key);
        if let Some(values) = self.recent.get_mut(&identity) {
            values.retain(|v| v != value);
        }
        if let Some(store) = &mut self.recent_store
            && let Err(error) = store.forget(&identity.0, &identity.1, value)
        {
            eprintln!("cannot forget a recent value of {}: {error}", identity.0);
        }
    }
}
