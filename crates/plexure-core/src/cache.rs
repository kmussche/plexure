//! Results kept in memory for nodes with `cache`: by what they are stored by, and
//! which of them to drop. The values themselves stay in the Python worker, under
//! the run which computed them: this only says which runs must not be forgotten.

use crate::graph::{Graph, MetadataId, NodeId, ParamKey};
use crate::protocol::{Output, RunId};
use crate::value::{Kind, ValueType};
use std::collections::HashMap;

/// The value of a parameter as far as it makes a difference to a function: `1`
/// and `1.0` are the same float.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Value {
    /// The bits of the number, of which there is one for zero and one for NaN.
    Float(u64),
    /// In decimal, without `+` and leading zeros: Python's are unbounded.
    Int(String),
    Bool(bool),
    Str(String),
    /// Which choices, by their position.
    Choice(Vec<u32>),
}

impl Value {
    /// What `text`, as entered for a parameter of `kind`, stands for.
    pub fn of(kind: Kind<'_>, text: &str) -> Option<Self> {
        let ty = match kind {
            Kind::Choice(choices) => return choices.indices(text).map(Self::Choice),
            Kind::Value(ty) => ty,
        };
        let text = ty.parse(text).ok()?;
        Some(match ty {
            ValueType::Float => {
                let number: f64 = text.parse().ok()?;
                let number = if number.is_nan() {
                    f64::NAN
                } else if number == 0.0 {
                    0.0
                } else {
                    number
                };
                Self::Float(number.to_bits())
            }
            ValueType::Int => {
                let negative = text.starts_with('-');
                let digits = text.trim_start_matches(['+', '-']).trim_start_matches('0');
                Self::Int(match digits {
                    "" => "0".into(),
                    _ if negative => format!("-{digits}"),
                    _ => digits.into(),
                })
            }
            ValueType::Bool => Self::Bool(text == "true"),
            ValueType::Str | ValueType::Path => Self::Str(text),
        })
    }
}

/// What a result is stored by: the values of the parameters upstream of its node
/// which can be given one (the others always have their Python default), what was
/// in the database where it is computed from that, and digests of the results of
/// nodes upstream which are tracked by value, instead of the parameters which only
/// these take.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Key {
    pub params: Vec<(ParamKey, Value)>,
    /// A digest of the stored results of each node in [`Graph::history_set`], and
    /// of the tables of metadata in [`Graph::table_set`]; the stamps of the
    /// files which parameters upstream name; the digests of the results of
    /// [`Graph::key_values`].
    pub data: Vec<(TrackedData, String)>,
}

/// What besides the values of parameters a result depends on, of its node or of
/// anything upstream of it, and which is known before it is computed. The files
/// a run says it reads ([`crate::protocol::Files`]) are known only after it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrackedData {
    Query(NodeId),
    Table { table: MetadataId, all: bool },
    /// The file a parameter of a path names.
    File(ParamKey),
    /// The result of a node tracked by value, see [`Graph::key_values`].
    Value {
        node: NodeId,
        tag: u64,
    },
}

impl Key {
    /// The key of `node` for the values `text` says parameters have; `None` while
    /// one of them has none. [`Self::data`] is for the caller to add.
    pub fn of(
        graph: &Graph,
        node: NodeId,
        text: impl Fn(ParamKey) -> Option<String>,
    ) -> Option<Self> {
        graph
            .key_parameters(node)
            .iter()
            .copied()
            .filter_map(|param| Some((param, graph.parameter_kind(param)?)))
            .map(|(param, kind)| Some((param, Value::of(kind, &text(param)?)?)))
            .collect::<Option<_>>()
            .map(|params| Self {
                params,
                data: Vec::new(),
            })
    }

    /// The parameters which keep `node` from having a key by [`Self::of`].
    pub fn missing(
        graph: &Graph,
        node: NodeId,
        text: impl Fn(ParamKey) -> Option<String>,
    ) -> Vec<ParamKey> {
        let missing = |&param: &ParamKey| {
            graph
                .parameter_kind(param)
                .is_some_and(|kind| text(param).and_then(|t| Value::of(kind, &t)).is_none())
        };
        graph
            .key_parameters(node)
            .iter()
            .copied()
            .filter(missing)
            .collect()
    }
}

/// A result which is kept.
#[derive(Clone, Debug)]
pub struct Entry {
    /// The run the worker has it under.
    pub run: RunId,
    pub output: Output,
    /// What was said about not storing it elsewhere.
    pub warning: Option<String>,
}

/// The results kept of one node.
#[derive(Debug, Default)]
pub struct Cache {
    /// By key, and for results with figures the theme they are drawn in; with
    /// when each was last used.
    entries: HashMap<(Key, Option<bool>), (u64, Entry)>,
    used: u64,
}

impl Cache {
    /// The result for `key`, with its figures (if any) in dark or light colors.
    pub fn get(&mut self, key: &Key, dark: bool) -> Option<Entry> {
        self.used += 1;
        for theme in [None, Some(dark)] {
            if let Some((used, entry)) = self.entries.get_mut(&(key.clone(), theme)) {
                *used = self.used;
                return Some(entry.clone());
            }
        }
        None
    }

    /// The result for `key` as [`Self::get`] has it, which stays as it is in the
    /// order of eviction.
    pub fn peek(&self, key: &Key, dark: bool) -> Option<&Entry> {
        [None, Some(dark)]
            .into_iter()
            .find_map(|theme| self.entries.get(&(key.clone(), theme)))
            .map(|(_, entry)| entry)
    }

    /// Keeps a result, at most `size` of them. A newer result for the same key
    /// stays, as when a stale run finishes late. Returns the runs which are not
    /// kept (any more).
    pub fn insert(
        &mut self,
        key: Key,
        dark: bool,
        entry: Entry,
        size: Option<usize>,
    ) -> Vec<RunId> {
        let theme = entry.output.figures.then_some(dark);
        // A result with figures and one without do not go together.
        let replaced: &[Option<bool>] = match theme {
            None => &[None, Some(false), Some(true)],
            Some(false) => &[None, Some(false)],
            Some(true) => &[None, Some(true)],
        };
        let newer = replaced.iter().any(|&theme| {
            let old = self.entries.get(&(key.clone(), theme));
            old.is_some_and(|(_, old)| old.run > entry.run)
        });
        if newer {
            return vec![entry.run];
        }
        let mut dropped: Vec<RunId> = replaced
            .iter()
            .filter_map(|&theme| self.entries.remove(&(key.clone(), theme)))
            .map(|(_, old)| old.run)
            .collect();
        self.used += 1;
        self.entries.insert((key, theme), (self.used, entry));
        while size.is_some_and(|size| self.entries.len() > size) {
            let oldest = self.entries.iter().min_by_key(|(_, (used, _))| *used);
            let Some(oldest) = oldest.map(|(key, _)| key.clone()) else {
                break;
            };
            dropped.extend(self.entries.remove(&oldest).map(|(_, old)| old.run));
        }
        dropped
    }

    /// Drops what is kept for `key`; returns its runs.
    pub fn remove(&mut self, key: &Key) -> Vec<RunId> {
        [None, Some(false), Some(true)]
            .into_iter()
            .filter_map(|theme| self.entries.remove(&(key.clone(), theme)))
            .map(|(_, old)| old.run)
            .collect()
    }

    /// What is kept, with the theme of its figures and when it was last used.
    pub fn entries(&self) -> impl Iterator<Item = (&Key, Option<bool>, u64, &Entry)> {
        let entries = self.entries.iter();
        entries.map(|((key, theme), (used, entry))| (key, *theme, *used, entry))
    }

    /// Puts back what [`Self::entries`] of another gave, in the order they
    /// were last used, the earliest first.
    pub fn put_back(&mut self, key: Key, theme: Option<bool>, entry: Entry) {
        self.used += 1;
        self.entries.insert((key, theme), (self.used, entry));
    }

    /// Drops the result of `run`.
    pub fn drop_run(&mut self, run: RunId) {
        self.entries.retain(|_, (_, entry)| entry.run != run);
    }

    pub fn contains(&self, run: RunId) -> bool {
        self.entries.values().any(|(_, entry)| entry.run == run)
    }

    pub fn runs(&self) -> impl Iterator<Item = RunId> + '_ {
        self.entries.values().map(|(_, entry)| entry.run)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::value::Choices;

    fn value(ty: ValueType, text: &str) -> Option<Value> {
        Value::of(Kind::Value(ty), text)
    }

    #[test]
    fn values_are_compared_not_their_text() {
        use ValueType::{Bool, Float, Int, Str};
        assert_eq!(value(Float, "1"), value(Float, " 1.0 "));
        assert_eq!(value(Float, "100"), value(Float, "1e2"));
        assert_eq!(value(Float, "-0.0"), value(Float, "0"));
        assert_eq!(value(Float, "nan"), value(Float, "-NaN"));
        assert_ne!(value(Float, "1"), value(Float, "-1"));
        assert_eq!(value(Int, "+007"), value(Int, "7"));
        assert_eq!(value(Int, "-0"), value(Int, "000"));
        assert_ne!(value(Int, "-1"), value(Int, "1"));
        assert_ne!(value(Str, "1"), value(Str, "1 "));
        assert_ne!(value(Bool, "true"), value(Bool, "false"));
        assert_eq!(value(Int, "x"), None);
        let choices = Choices {
            options: vec!["R".into(), "W".into()],
            multiple: true,
        };
        let flags = |text| Value::of(Kind::Choice(&choices), text);
        assert_eq!(flags("W|R"), flags("R|W"));
        assert_ne!(flags(""), flags("R"));
    }

    fn key(n: u64) -> Key {
        let parameter = crate::graph::ParamId(0);
        Key {
            params: vec![(ParamKey::Explicit { parameter }, Value::Float(n))],
            data: Vec::new(),
        }
    }

    fn entry(run: RunId, figures: bool) -> Entry {
        let output = Output {
            figures,
            ..Output::default()
        };
        Entry {
            run,
            output,
            warning: None,
        }
    }

    #[test]
    fn the_least_recently_used_makes_room() {
        let mut cache = Cache::default();
        for n in 0..2 {
            assert!(
                cache
                    .insert(key(n), false, entry(n, false), Some(2))
                    .is_empty()
            );
        }
        assert_eq!(cache.get(&key(0), false).unwrap().run, 0);
        assert_eq!(cache.insert(key(2), false, entry(2, false), Some(2)), [1]);
        assert!(cache.get(&key(1), false).is_none());
        assert!(cache.contains(0) && cache.contains(2));
        assert_eq!(cache.remove(&key(0)), [0]);
        assert_eq!(cache.runs().collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn figures_are_kept_by_theme() {
        let mut cache = Cache::default();
        cache.insert(key(0), false, entry(1, true), None);
        assert!(cache.get(&key(0), true).is_none());
        cache.insert(key(0), true, entry(2, true), None);
        assert_eq!(cache.get(&key(0), false).unwrap().run, 1);
        assert_eq!(cache.get(&key(0), true).unwrap().run, 2);
        // Without figures it is one result for both.
        assert_eq!(cache.insert(key(0), true, entry(3, false), None), [1, 2]);
        assert_eq!(cache.get(&key(0), false).unwrap().run, 3);
    }

    #[test]
    fn a_newer_result_is_not_replaced_by_an_older_one() {
        let mut cache = Cache::default();
        cache.insert(key(0), false, entry(2, false), None);
        assert_eq!(cache.insert(key(0), false, entry(1, false), None), [1]);
        assert_eq!(cache.get(&key(0), false).unwrap().run, 2);
    }
}
