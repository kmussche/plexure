//! Parameter jobs: nodes computed for many values of their parameters, in the
//! background and without changing the values shown, to fill the cache and the
//! database. A [`Job`] says which nodes (only those which keep results) and,
//! for some of the parameters they depend on, which values; the Cartesian
//! product of those is computed, one combination after the other, each in a
//! context of its own below the job's scope (see `scopes.rs`, `engine.rs`) with
//! [`Priority::Background`], so that it gives way to what the user does.
//!
//! A job names nodes and parameters as they are across reloads (by name, and
//! by label and type), so that it can be saved with the file. [`Job::resolve`]
//! finds them in a graph, [`Jobs`] runs those of a file in its engine.

mod export;

pub use export::{
    Export, ExportStatus, ExportTask, Format, Held, Part, PendingFile, Piece, Rendered, Written,
    check as check_export, default_pattern, full_path, parse_template, sanitize,
};

use crate::contexts::FIRST_SESSION_CONTEXT;
use crate::engine::{ContextId, Engine, Flushes, NodeState, Param, Priority};
use crate::graph::{Graph, NodeId, ParamKey};
use crate::scopes::{Identity, ScopeId, ScopeTree};
use crate::value::{Kind, Limits, ValueType};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

/// Tells jobs apart.
pub type JobId = u64;

/// Above this many combinations, a job is only started when the user says so
/// again (the UI asks, the command line wants `--yes`).
pub const CONFIRM_ABOVE: usize = 1000;

/// The most values one axis may have, so that a range with a tiny step does
/// not take all memory.
const MAX_VALUES: usize = 100_000;

/// The most failures a job keeps to tell, of the latest.
const MAX_FAILURES: usize = 20;

/// How many labels of the combinations runs were of are kept, for the runs
/// which end after their combination was done with.
const MAX_LABELS: usize = 1024;

/// The values one parameter takes in a job.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Values {
    /// These, as they would be entered.
    List { values: Vec<String> },
    /// Numbers from `start` on, `step` apart, up to `stop` (included if hit).
    Range {
        start: String,
        stop: String,
        step: String,
    },
    /// Every choice: of a `bool`, an enum, a `Literal` or a parameter with
    /// `choices`.
    AllChoices,
    /// The values used, which `keep_recent` keeps.
    Recent,
}

/// A parameter of a job and its values. The parameter is named as saved values
/// name it: by label and type.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Axis {
    pub label: String,
    pub ty: String,
    pub values: Values,
}

/// What a job computes; see the module.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Job {
    #[serde(default)]
    pub id: JobId,
    /// What the user calls it; empty for the names of the targets.
    #[serde(default)]
    pub name: String,
    /// The nodes to compute, by name: only nodes which keep results, or whose
    /// result is exported.
    pub targets: Vec<String>,
    /// The nodes with `confirm=True` the user included, by name: they run
    /// without asking in every combination.
    #[serde(default)]
    pub confirmed: Vec<String>,
    /// In the order they were added; the last changes fastest.
    #[serde(default)]
    pub axes: Vec<Axis>,
    /// Saved with the file and run whenever the session is idle; else run
    /// once.
    #[serde(default)]
    pub automatic: bool,
    /// The most combinations computed at a time, at least 1.
    #[serde(default = "one")]
    pub parallel: u32,
    /// Results of targets written to files, for every combination.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<Export>,
    /// The directory the paths of the exports are relative to: relative to the
    /// root of the session, or absolute. `None` is the root, whichever it is
    /// at the time of writing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<String>,
    /// The scope (by id) whose values the combinations take for what the axes
    /// do not set: they are contexts below it. `None` is the main scope, where
    /// the engine computes what nothing demands.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<ScopeId>,
    /// Declared in the code of the file (`plexure.job`): kept by the file, not
    /// by the session, so that it cannot be saved over or deleted, only run,
    /// paused and cancelled. Never stored.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub from_code: bool,
}

/// A job the file declares with `plexure.job(...)`, as the worker reports it
/// when it has imported the file.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct CodeJob {
    /// Without an id; `from_code` is set by [`Jobs::set_code`].
    pub job: Job,
    /// What is wrong with the declaration, as far as the file itself can
    /// tell (an object which is no node, a parameter which is not there): the
    /// job is listed with them and cannot run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
}

impl CodeJob {
    /// `jobs` as JSON, as the worker sends them.
    pub fn list_json(jobs: &[CodeJob]) -> String {
        serde_json::to_string(jobs).unwrap_or_else(|_| "[]".to_owned())
    }
}

fn one() -> u32 {
    1
}

impl Default for Job {
    fn default() -> Self {
        Self {
            id: 0,
            name: String::new(),
            targets: Vec::new(),
            confirmed: Vec::new(),
            axes: Vec::new(),
            automatic: false,
            parallel: 1,
            exports: Vec::new(),
            base: None,
            scope: None,
            from_code: false,
        }
    }
}

/// A combination which did not give the targets a result, and why.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobFailure {
    /// The values, as `label=value, …`.
    pub values: String,
    pub message: String,
}

/// How a job of the file shown stands, for [`crate::Snapshot::jobs`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct JobStatus {
    pub job: Job,
    /// How many combinations there are; 0 if it cannot run.
    pub total: usize,
    /// How many were gone over in this pass, failed ones included.
    pub done: usize,
    /// How many of those failed.
    pub failed: usize,
    /// The latest failures.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<JobFailure>,
    pub paused: bool,
    /// The combinations underway, as `label=value, …`.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub current: Vec<String>,
    /// Why it cannot run, or what of it was dropped as the graph no longer has
    /// it.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub problems: Vec<String>,
    /// Whether it cannot run at all (see `problems`).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub broken: bool,
    /// What each export wrote in this pass, in the order of the job's.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub exports: Vec<ExportStatus>,
    /// The latest failures of exports: the combination and why no file was
    /// written.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub export_failures: Vec<JobFailure>,
    /// Files which exist with other bytes and wait to be confirmed (or
    /// discarded).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending: Vec<PendingFile>,
    /// The path of the job's scope, as the session has it now: filled in by
    /// the session, which owns the scopes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scope: Option<String>,
    /// A job of the code which was not started (or was cancelled): it waits
    /// for the user to run it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub idle: bool,
}

impl JobStatus {
    /// Whether every combination was gone over and nothing is underway.
    pub fn finished(&self) -> bool {
        !self.broken && !self.idle && self.done >= self.total && self.current.is_empty()
    }
}

impl Job {
    /// What it is called: its name, else the names of its targets.
    pub fn title(&self) -> String {
        if self.name.trim().is_empty() {
            self.targets.join(", ")
        } else {
            self.name.clone()
        }
    }

    /// The nodes of `graph` it computes which are there.
    fn target_ids(&self, graph: &Graph) -> Vec<NodeId> {
        self.targets
            .iter()
            .filter_map(|name| node_named(graph, name))
            .collect()
    }

    /// The nodes with `confirm=True` it would run: its targets with it and the
    /// nodes upstream of them, on every branch the combinations can choose.
    pub fn needs_confirming(&self, graph: &Graph) -> Vec<NodeId> {
        confirm_nodes(graph, &self.target_ids(graph))
    }

    /// Finds what it names in `graph` (that of the root, with `params` its
    /// parameters there, for their limits and recent values) and lists its
    /// combinations. Targets and parameters which are gone are left out, with
    /// a warning; it fails if nothing is left to compute, a value is refused, a
    /// node to be confirmed is not included, and so on.
    pub fn resolve(&self, graph: &Graph, params: &[Param]) -> Result<ResolvedJob, Vec<String>> {
        let wide = graph.all_branches();
        let mut warnings = Vec::new();
        let mut errors = Vec::new();
        let mut targets = Vec::new();
        for name in &self.targets {
            match node_named(&wide, name) {
                None => warnings.push(format!("the node `{name}` is gone")),
                Some(id)
                    if !wide.nodes()[id.0].storage.any()
                        && !self.exports.iter().any(|e| e.node == *name) =>
                {
                    warnings.push(format!(
                        "`{name}` keeps no results (`cache` or `persist`) any more"
                    ));
                }
                Some(id) if !targets.contains(&id) => targets.push(id),
                Some(_) => {}
            }
        }
        if targets.is_empty() {
            errors.push("there is no node to compute".to_owned());
        }
        let confirmed: BTreeSet<NodeId> = self
            .confirmed
            .iter()
            .filter_map(|name| node_named(&wide, name))
            .collect();
        for id in confirm_nodes(&wide, &targets) {
            if !confirmed.contains(&id) {
                let name = &wide.nodes()[id.0].name;
                errors.push(format!(
                    "`{name}` has to be confirmed: include it to run it in every combination"
                ));
            }
        }
        let axes = self.expand_axes(&wide, params, &targets, &mut warnings, &mut errors);
        let labels: Vec<String> = axes.iter().map(|(k, _)| wide.parameter_label(*k)).collect();
        let varying: Vec<(&str, usize)> = labels
            .iter()
            .zip(&axes)
            .filter(|(_, (_, values))| values.len() > 1)
            .map(|(label, (_, values))| (label.as_str(), values.len()))
            .collect();
        let mut exports = Vec::new();
        for (index, export) in self.exports.iter().enumerate() {
            let Some(node) = node_named(&wide, &export.node) else {
                warnings.push(format!(
                    "the node `{}` of an export is gone",
                    export.node
                ));
                continue;
            };
            if !targets.contains(&node) {
                errors.push(format!(
                    "`{}` is exported but not computed: it has to be one of the targets",
                    export.node
                ));
                continue;
            }
            let known = labels.iter().map(String::as_str).collect();
            match export::check(export, wide.node(node), &known, &varying) {
                Ok((format, parts, pattern)) => exports.push(ResolvedExport {
                    index,
                    node,
                    parts,
                    format,
                    pattern,
                }),
                Err(why) => errors.push(why),
            }
        }
        if !errors.is_empty() {
            errors.extend(warnings);
            return Err(errors);
        }
        let resolved = ResolvedJob {
            targets,
            confirmed,
            axes,
            labels,
            exports,
            warnings,
        };
        if let Err(why) = resolved.check_paths(&wide, &self.exports) {
            return Err(vec![why]);
        }
        Ok(resolved)
    }
}

impl Job {
    /// The values of the axes which `targets` depend on, as `graph` (all
    /// branches) has them.
    fn expand_axes(
        &self,
        wide: &Graph,
        params: &[Param],
        targets: &[NodeId],
        warnings: &mut Vec<String>,
        errors: &mut Vec<String>,
    ) -> Vec<(ParamKey, Vec<String>)> {
        let offered = offered_parameters(wide, targets);
        let mut axes: Vec<(ParamKey, Vec<String>)> = Vec::new();
        for axis in &self.axes {
            let key = offered.iter().copied().find(|&key| {
                wide.parameter_label(key) == axis.label && wide.parameter_type(key) == axis.ty
            });
            let Some(key) = key else {
                if !targets.is_empty() {
                    warnings.push(format!(
                        "the parameter `{}` is gone, or no node computed depends on it",
                        axis.label
                    ));
                }
                continue;
            };
            if axes.iter().any(|(k, _)| *k == key) {
                continue;
            }
            let param = params.iter().find(|p| p.key == key);
            match expand(wide, key, param, &axis.values) {
                Ok(values) => axes.push((key, values)),
                Err(why) => errors.push(format!("{}: {why}", axis.label)),
            }
        }
        axes
    }

    /// The labels of the axes of this job as they are now, and those with
    /// more than one value, with how many (quietly: `resolve` tells what is
    /// wrong with them).
    fn quiet_axes(&self, wide: &Graph, params: &[Param]) -> (Vec<String>, Vec<(String, usize)>) {
        let targets: Vec<NodeId> = self
            .targets
            .iter()
            .filter_map(|name| node_named(wide, name))
            .collect();
        let axes = self.expand_axes(wide, params, &targets, &mut Vec::new(), &mut Vec::new());
        let labels = axes.iter().map(|(k, _)| wide.parameter_label(*k)).collect();
        let varying = axes
            .iter()
            .filter(|(_, values)| values.len() > 1)
            .map(|(key, values)| (wide.parameter_label(*key), values.len()))
            .collect();
        (labels, varying)
    }

    /// The labels of the axes of this job as they are now: what `{label}` of a
    /// path may be.
    pub fn labels(&self, graph: &Graph, params: &[Param]) -> Vec<String> {
        self.quiet_axes(&graph.all_branches(), params).0
    }

    /// The pattern the export of `node` has while its path is empty (see
    /// [`default_pattern`]), for the axes of this job as they are now.
    pub fn default_pattern(&self, graph: &Graph, params: &[Param], node: &str) -> String {
        let wide = graph.all_branches();
        let (_, varying) = self.quiet_axes(&wide, params);
        let varying: Vec<&str> = varying.iter().map(|(label, _)| label.as_str()).collect();
        let batch = node_named(&wide, node)
            .and_then(|id| wide.node(id))
            .is_some_and(|n| n.image.as_ref().is_some_and(|i| i.batch.is_some()));
        let table = node_named(&wide, node)
            .and_then(|id| wide.node(id))
            .is_some_and(|n| n.view == Some(crate::graph::ViewKind::Table));
        default_pattern(table, batch, &varying)
    }

    /// Why each of the exports of this job is refused (`None`: it is fine), in
    /// the order of [`Self::exports`], for the editor to say under its field.
    pub fn export_problems(&self, graph: &Graph, params: &[Param]) -> Vec<Option<String>> {
        let wide = graph.all_branches();
        let (labels, varying) = self.quiet_axes(&wide, params);
        let known: BTreeSet<&str> = labels.iter().map(String::as_str).collect();
        let varying: Vec<(&str, usize)> = varying.iter().map(|(l, n)| (l.as_str(), *n)).collect();
        let checked = |export: &Export| {
            let node = node_named(&wide, &export.node).and_then(|id| wide.node(id));
            export::check(export, node, &known, &varying).err()
        };
        self.exports.iter().map(checked).collect()
    }
}

/// The axes of a job of `targets` which fix every parameter they depend on to
/// the value it has in `context`: one value each, as that context has it, the
/// conditions which choose branches included. A parameter a node defines is
/// not fixed: it follows from the others.
pub fn freeze(engine: &Engine, context: ContextId, targets: &[String]) -> Result<Vec<Axis>, String> {
    let graph = engine
        .graph_in(context)
        .ok_or("the values it was to fix are gone")?;
    let params = engine.params_in(context).unwrap_or_default();
    freeze_axes(graph, &params, targets, false)
}

/// [`freeze`] with the parameters `params` has in `graph`. A parameter without
/// a value is an error, or left out if `lenient`.
pub fn freeze_axes(
    graph: &Graph,
    params: &[Param],
    targets: &[String],
    lenient: bool,
) -> Result<Vec<Axis>, String> {
    let mut keys = BTreeSet::new();
    for name in targets {
        let node = node_named(graph, name).ok_or_else(|| format!("the node `{name}` is gone"))?;
        keys.extend(graph.parameter_set(node).iter().copied());
    }
    let mut axes = Vec::new();
    for key in graph.parameter_keys() {
        if !keys.contains(&key) || graph.parameter_source(key).is_some() {
            continue;
        }
        let label = graph.parameter_label(key);
        let text = params
            .iter()
            .find(|p| p.key == key)
            .and_then(|p| p.state.text.clone());
        let Some(text) = text else {
            if lenient {
                continue;
            }
            return Err(format!("`{label}` has no value"));
        };
        axes.push(Axis {
            label,
            ty: graph.parameter_type(key).to_owned(),
            values: Values::List { values: vec![text] },
        });
    }
    Ok(axes)
}

/// A [`Job`] as a graph has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedJob {
    pub targets: Vec<NodeId>,
    /// The `confirm` nodes which run without asking.
    pub confirmed: BTreeSet<NodeId>,
    /// The parameters given values, with them, in the order of the job.
    pub axes: Vec<(ParamKey, Vec<String>)>,
    /// Of the parameters of `axes`.
    labels: Vec<String>,
    /// The exports whose node is there, with what their paths make of it.
    pub exports: Vec<ResolvedExport>,
    /// What was left out, as it is gone.
    pub warnings: Vec<String>,
}

/// An [`Export`] as a graph has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedExport {
    /// Its place in [`Job::exports`].
    pub index: usize,
    pub node: NodeId,
    pub parts: Vec<export::Part>,
    pub format: Format,
    /// What it writes by: its path, or the default pattern if that is empty.
    pub pattern: String,
}

impl ResolvedJob {
    /// How many combinations there are; one without axes.
    pub fn count(&self) -> usize {
        self.axes
            .iter()
            .map(|(_, values)| values.len())
            .fold(1, usize::saturating_mul)
    }

    /// Combination `index` (below [`Self::count`]): the last axis changes
    /// fastest.
    pub fn combination(&self, mut index: usize) -> Vec<(ParamKey, String)> {
        let mut values = vec![None; self.axes.len()];
        for (i, (key, choices)) in self.axes.iter().enumerate().rev() {
            let n = choices.len().max(1);
            values[i] = Some((*key, choices[index % n].clone()));
            index /= n;
        }
        values.into_iter().flatten().collect()
    }

    /// Where combination `index` writes the result of export `export` of
    /// `exports` (the job's), relative to the base directory.
    pub fn path(&self, graph: &Graph, export: &ResolvedExport, index: usize) -> Rendered {
        let values = self.combination(index);
        let name = graph.node(export.node).map_or("", |n| n.name.as_str());
        let value = |label: &str| {
            let at = self.labels.iter().position(|l| l == label)?;
            Some(values.get(at)?.1.clone())
        };
        Rendered::new(&export.parts, name, value)
    }

    /// Fails if two files of different combinations or exports would be the
    /// same.
    fn check_paths(&self, graph: &Graph, exports: &[Export]) -> Result<(), String> {
        let mut seen: BTreeMap<Rendered, (usize, usize)> = BTreeMap::new();
        for index in 0..self.count() {
            for export in &self.exports {
                let rendered = self.path(graph, export, index);
                if let Some(&(other, which)) = seen.get(&rendered) {
                    let given = &exports[export.index];
                    let first = self.describe(other);
                    let second = self.describe(index);
                    return Err(if which == export.index {
                        format!(
                            "`{}` gives two combinations the same file, `{}` ({first} and \
                             {second}): name the parameters which differ in it",
                            given.path,
                            rendered.path(0)
                        )
                    } else {
                        format!(
                            "the exports of `{}` and `{}` write the same file, `{}`",
                            exports[which].node,
                            given.node,
                            rendered.path(0)
                        )
                    });
                }
                seen.insert(rendered, (index, export.index));
            }
        }
        Ok(())
    }

    /// All combinations, in order.
    pub fn combinations(&self) -> impl Iterator<Item = Vec<(ParamKey, String)>> + '_ {
        (0..self.count()).map(|i| self.combination(i))
    }

    /// Combination `index` as text, `label=value, …`.
    pub fn describe(&self, index: usize) -> String {
        let values = self.combination(index);
        let parts: Vec<String> = values
            .iter()
            .zip(&self.labels)
            .map(|((_, value), label)| format!("{label}={value}"))
            .collect();
        if parts.is_empty() {
            "the values of the inputs".to_owned()
        } else {
            parts.join(", ")
        }
    }
}

fn node_named(graph: &Graph, name: &str) -> Option<NodeId> {
    graph.nodes().iter().find(|n| n.name == name).map(|n| n.id)
}

/// Whether a job may write the result of `node` to a file.
pub fn exportable(node: &crate::graph::Node) -> bool {
    matches!(
        node.view,
        Some(
            crate::graph::ViewKind::Image
                | crate::graph::ViewKind::Plot
                | crate::graph::ViewKind::Table
        )
    )
}

/// The nodes a job may compute: those which keep results, and those whose
/// images, plots and tables it may write to files.
pub fn candidates(graph: &Graph) -> Vec<NodeId> {
    let nodes = graph.nodes().iter();
    let wanted = |n: &&crate::graph::Node| n.storage.any() || exportable(n);
    nodes.filter(wanted).map(|n| n.id).collect()
}

/// What computing `targets` takes, whichever branches are chosen: they, the
/// nodes upstream of them, and the nodes defining parameters of those.
fn needed(wide: &Graph, targets: &[NodeId]) -> BTreeSet<NodeId> {
    let mut needed = BTreeSet::new();
    let mut todo = targets.to_vec();
    while let Some(node) = todo.pop() {
        if !needed.insert(node) {
            continue;
        }
        todo.extend(wide.upstream_nodes(node));
        let sources = wide.parameter_set(node).iter();
        todo.extend(sources.filter_map(|&key| wide.parameter_source(key)));
    }
    needed
}

/// The nodes with `confirm=True` which computing `targets` may run, on any
/// branch.
pub fn confirm_nodes(graph: &Graph, targets: &[NodeId]) -> Vec<NodeId> {
    let wide = graph.all_branches();
    let needed = needed(&wide, targets);
    let confirm = |id: &&NodeId| wide.node(**id).is_some_and(|n| n.confirm);
    needed.iter().filter(confirm).copied().collect()
}

/// The parameters a job of `targets` can give values: those they depend on,
/// on any branch, in the order of the graph.
pub fn offered_parameters(graph: &Graph, targets: &[NodeId]) -> Vec<ParamKey> {
    let wide = graph.all_branches();
    let set: BTreeSet<ParamKey> = targets
        .iter()
        .flat_map(|&t| wide.parameter_set(t).iter().copied())
        .collect();
    let keys = wide.parameter_keys().into_iter();
    keys.filter(|key| set.contains(key) && wide.parameter_kind(*key).is_some())
        .collect()
}

/// Whether [`Values::AllChoices`] means something for a parameter.
pub fn has_choices(graph: &Graph, key: ParamKey, limits: Option<&Limits>) -> bool {
    limits.is_some_and(|l| l.choices.is_some())
        || matches!(
            graph.parameter_kind(key),
            Some(Kind::Choice(_) | Kind::Value(ValueType::Bool))
        )
}

/// Whether [`Values::Range`] means something for a parameter.
pub fn has_range(graph: &Graph, key: ParamKey, limits: Option<&Limits>) -> bool {
    limits.is_none_or(|l| l.choices.is_none())
        && matches!(
            graph.parameter_kind(key),
            Some(Kind::Value(ValueType::Int | ValueType::Float))
        )
}

/// The values of an axis, checked as entering them would be.
fn expand(
    graph: &Graph,
    key: ParamKey,
    param: Option<&Param>,
    values: &Values,
) -> Result<Vec<String>, String> {
    let Some(kind) = graph.parameter_kind(key) else {
        return Err("it cannot be given a value".into());
    };
    // Those of the root, else those the graph says.
    let declared = match key {
        ParamKey::Explicit { parameter } => graph.parameter(parameter).map(|p| &p.limits),
        ParamKey::Implicit { .. } => None,
    };
    let limits = param
        .and_then(|p| p.limits.as_ref())
        .or(declared.filter(|l| !l.is_empty()));
    let texts: Vec<String> = match values {
        Values::List { values } => values.clone(),
        Values::Range { start, stop, step } => {
            if !has_range(graph, key, limits) {
                return Err("only numbers have ranges".into());
            }
            let Kind::Value(ty) = kind else {
                unreachable!("a range is of numbers")
            };
            range(ty, start, stop, step)?
        }
        Values::AllChoices => match (limits.and_then(Limits::labels), kind) {
            (Some(labels), _) => labels.options,
            (None, Kind::Choice(choices)) => choices.options.clone(),
            (None, Kind::Value(ValueType::Bool)) => vec!["false".into(), "true".into()],
            _ => return Err("it has no choices".into()),
        },
        Values::Recent => param.map(|p| p.recent.clone()).unwrap_or_default(),
    };
    let mut checked: Vec<String> = Vec::new();
    let mut refused = Vec::new();
    for text in texts {
        let parsed = match limits {
            Some(limits) => limits.parse(kind, &text),
            None => kind.parse(&text),
        };
        match parsed {
            Ok(value) if !checked.contains(&value) => checked.push(value),
            Ok(_) => {}
            Err(why) => refused.push(why),
        }
    }
    if !refused.is_empty() {
        return Err(refused.join("; "));
    }
    if checked.is_empty() {
        return Err("there are no values".into());
    }
    Ok(checked)
}

/// The digits after the point of a number written without an exponent.
fn decimals(text: &str) -> Option<usize> {
    let text = text.trim();
    let plain = text
        .bytes()
        .all(|b| b.is_ascii_digit() || matches!(b, b'+' | b'-' | b'.'));
    plain.then(|| text.split_once('.').map_or(0, |(_, after)| after.len()))
}

/// The numbers of a range, as text: `start + i * step` (so that steps which
/// are no binary fractions do not add up errors), rounded to the digits the
/// bounds and step are written with.
pub fn range(ty: ValueType, start: &str, stop: &str, step: &str) -> Result<Vec<String>, String> {
    let too_many = || format!("a range has at most {MAX_VALUES} values");
    match ty {
        ValueType::Int => {
            let number = |text: &str| {
                text.trim()
                    .parse::<i128>()
                    .map_err(|_| format!("`{text}` is not an int"))
            };
            let (a, b, s) = (number(start)?, number(stop)?, number(step)?);
            if s == 0 {
                return Err("the step cannot be 0".into());
            }
            if (b - a).signum() * s.signum() < 0 {
                return Err("the step goes away from the end".into());
            }
            let n = (b - a) / s + 1;
            if n > MAX_VALUES as i128 {
                return Err(too_many());
            }
            Ok((0..n).map(|i| (a + i * s).to_string()).collect())
        }
        ValueType::Float => {
            let number = |text: &str| {
                let value = text.trim().parse::<f64>().ok().filter(|v| v.is_finite());
                value.ok_or_else(|| format!("`{text}` is not a number"))
            };
            let (a, b, s) = (number(start)?, number(stop)?, number(step)?);
            if s == 0.0 {
                return Err("the step cannot be 0".into());
            }
            let steps = (b - a) / s;
            if steps < -1e-9 {
                return Err("the step goes away from the end".into());
            }
            // Hitting the end within what rounding errs by.
            let n = (steps + 1e-9).floor() + 1.0;
            if n > MAX_VALUES as f64 {
                return Err(too_many());
            }
            let digits = [start, stop, step].map(decimals);
            let digits = digits.into_iter().collect::<Option<Vec<usize>>>();
            let digits = digits.map(|d| d.into_iter().max().unwrap_or(0).min(15));
            Ok((0..n as usize)
                .map(|i| {
                    let value = a + i as f64 * s;
                    let value = match digits {
                        Some(d) => {
                            let scale = 10f64.powi(d as i32);
                            (value * scale).round() / scale
                        }
                        None => value,
                    };
                    // `-0` is `0`.
                    let value = if value == 0.0 { 0.0 } else { value };
                    format!("{value}")
                })
                .collect())
        }
        _ => Err("only numbers have ranges".into()),
    }
}

/// A combination being computed.
#[derive(Clone, Debug)]
struct Underway {
    context: ContextId,
    index: usize,
    /// Of the pass it was started in: one of an earlier pass counts for
    /// nothing.
    pass: u64,
    /// Its targets are done, and the files of these exports are still to be
    /// written (by [`ExportTask::id`]): until then the context, which keeps
    /// the results, stays.
    waiting: Vec<u64>,
    /// The outcome of the combination, once it waits for its exports.
    outcome: Option<Result<(), String>>,
}

/// A job and how far it is.
#[derive(Debug)]
struct Running {
    job: Job,
    resolved: Result<ResolvedJob, Vec<String>>,
    /// Counts the times it went over the combinations from the start.
    pass: u64,
    /// The next combination to start.
    next: usize,
    /// Combinations to start before `next`: those whose context went.
    retry: Vec<usize>,
    done: usize,
    failed: usize,
    failures: Vec<JobFailure>,
    paused: bool,
    underway: Vec<Underway>,
    /// Started by someone who may only write below the root.
    confined: bool,
    /// What each of the job's exports wrote in this pass.
    exports: Vec<ExportStatus>,
    export_failures: Vec<JobFailure>,
    /// Files which exist with other bytes, kept until confirmed or discarded:
    /// of this pass.
    held: Vec<HeldFile>,
    /// A job run once keeps the values it started with: those in effect in
    /// its scope then, by identity, set in every combination whatever the
    /// scope has later. Empty for automatic jobs, which follow the scope.
    frozen: Vec<(Identity, Option<String>)>,
    /// What an automatic job last saw of the values in effect in its scope
    /// (those its axes set left out), to start over when they change.
    seen: Option<Vec<(Identity, Option<String>)>>,
    /// What is wrong with a job of the code before a graph is looked at: it
    /// cannot run until the file is fixed.
    declared: Vec<String>,
    /// A job of the code which waits to be run: not one the file makes
    /// automatic, or one the user cancelled.
    idle: bool,
}

/// A file of a pass which waits for the user.
#[derive(Debug)]
struct HeldFile {
    /// Its place in [`Job::exports`].
    export: usize,
    /// `label=value, …` of the combination.
    combination: String,
    file: Held,
}

/// A file the user confirmed, to be written: from [`Jobs::take_held`].
#[derive(Debug)]
pub struct Confirmed {
    pub job: JobId,
    /// Its place in the job's exports.
    pub export: usize,
    pub combination: String,
    pub file: Held,
    /// The job was started by someone who may only write below the root.
    pub confined: bool,
    pub base: Option<String>,
}

impl Running {
    fn new(job: Job, engine: &Engine) -> Self {
        Self::declared(job, Vec::new(), engine)
    }

    /// A job with `declared` problems, which keep it from running.
    fn declared(job: Job, declared: Vec<String>, engine: &Engine) -> Self {
        let resolved = Self::resolved(&job, &declared, engine);
        Self {
            job,
            resolved,
            pass: 0,
            next: 0,
            retry: Vec::new(),
            done: 0,
            failed: 0,
            failures: Vec::new(),
            paused: false,
            underway: Vec::new(),
            confined: false,
            exports: Vec::new(),
            export_failures: Vec::new(),
            held: Vec::new(),
            frozen: Vec::new(),
            seen: None,
            idle: false,
            declared,
        }
        .with_exports()
    }

    /// How `job` stands in the graph of `engine`: it cannot run if `declared`
    /// has problems, which come first.
    fn resolved(
        job: &Job,
        declared: &[String],
        engine: &Engine,
    ) -> Result<ResolvedJob, Vec<String>> {
        let resolved = job.resolve(engine.graph(), &engine.params());
        if declared.is_empty() {
            return resolved;
        }
        let mut problems = declared.to_vec();
        match resolved {
            Ok(resolved) => problems.extend(resolved.warnings),
            Err(more) => problems.extend(more),
        }
        Err(problems)
    }

    fn with_exports(mut self) -> Self {
        self.exports = self.export_statuses();
        self
    }

    /// Nothing done yet, by what each export writes by.
    fn export_statuses(&self) -> Vec<ExportStatus> {
        let patterns = |index: usize, export: &Export| {
            let resolved = self.resolved.as_ref().ok();
            let found = resolved.and_then(|r| r.exports.iter().find(|e| e.index == index));
            match found {
                Some(found) => found.pattern.clone(),
                None => export.path.clone(),
            }
        };
        let exports = self.job.exports.iter().enumerate();
        exports
            .map(|(i, export)| ExportStatus::new(export, &patterns(i, export)))
            .collect()
    }

    /// Goes over the combinations from the start again. What is underway
    /// goes on, but counts for nothing.
    fn restart(&mut self) {
        self.pass += 1;
        self.next = 0;
        self.retry.clear();
        self.done = 0;
        self.failed = 0;
        self.failures.clear();
        self.exports = self.export_statuses();
        self.export_failures.clear();
        self.held.clear();
    }

    fn total(&self) -> usize {
        self.resolved.as_ref().map_or(0, ResolvedJob::count)
    }

    /// The next combination to start, if there is one.
    fn take_next(&mut self) -> Option<usize> {
        if let Some(index) = self.retry.pop() {
            return Some(index);
        }
        (self.next < self.total()).then(|| {
            self.next += 1;
            self.next - 1
        })
    }

    fn note(&mut self, underway: Underway, outcome: Result<(), String>) {
        if underway.pass != self.pass {
            return;
        }
        self.done += 1;
        if let Err(message) = outcome {
            self.failed += 1;
            let values = match &self.resolved {
                Ok(resolved) => resolved.describe(underway.index),
                Err(_) => String::new(),
            };
            self.failures.push(JobFailure { values, message });
            if self.failures.len() > MAX_FAILURES {
                self.failures.remove(0);
            }
        }
    }

    /// Notes that an export of combination `underway` failed.
    fn export_failed(&mut self, export: usize, values: String, message: String) {
        if let Some(status) = self.exports.get_mut(export) {
            status.failed += 1;
        }
        self.export_failures.push(JobFailure { values, message });
        if self.export_failures.len() > MAX_FAILURES {
            self.export_failures.remove(0);
        }
    }

    fn drop_contexts(&mut self, engine: &mut Engine) {
        for underway in self.underway.drain(..) {
            engine.drop_context(underway.context);
        }
    }
}

/// How the targets of a combination stand in its context: `None` while they
/// are underway, else whether they all have a result, or why not.
fn settled(engine: &Engine, context: ContextId, targets: &[NodeId]) -> Option<Result<(), String>> {
    let Some(states) = engine.node_states_in(context) else {
        return Some(Err("it was dropped".into()));
    };
    let graph = engine.graph_in(context).unwrap_or(engine.graph());
    let name = |node: NodeId| graph.node(node).map_or("?", |n| n.name.as_str());
    let mut outcome = Ok(());
    for &target in targets {
        let why = match states.get(target.0)? {
            NodeState::Pending | NodeState::Running { .. } => return None,
            NodeState::Done { .. } => continue,
            NodeState::Failed { failure } => format!("{}: {}", name(target), failure.message),
            NodeState::UpstreamFailed { node } => {
                format!("{}: `{}` failed", name(target), name(*node))
            }
            NodeState::Cancelled { node } => {
                format!("{}: `{}` was cancelled", name(target), name(*node))
            }
            NodeState::Blocked { node, .. } => {
                format!("{}: `{}` waits to be confirmed", name(target), name(*node))
            }
            NodeState::Waiting => format!("{}: a value is missing", name(target)),
            NodeState::Browser => format!("{}: computed by browsers", name(target)),
            NodeState::Idle => format!("{}: not computed", name(target)),
            NodeState::Disabled { node } => {
                let unconnected = engine.graph().node(*node).and_then(|n| n.unconnected());
                match unconnected {
                    Some(input) => format!(
                        "{}: input `{input}` of `{}` is not connected",
                        name(target),
                        name(*node)
                    ),
                    None => format!("{}: `{}` is disabled", name(target), name(*node)),
                }
            }
        };
        if outcome.is_ok() {
            outcome = Err(why);
        }
    }
    Some(outcome)
}

/// The nodes recomputed or cleared between `before` and `now`.
fn flushed(before: &Flushes, now: &Flushes) -> BTreeSet<NodeId> {
    let counted = [
        (&before.recomputed, &now.recomputed),
        (&before.cleared, &now.cleared),
    ];
    let mut changed = BTreeSet::new();
    for (before, now) in counted {
        let nodes = before.keys().chain(now.keys());
        changed.extend(nodes.filter(|node| before.get(node) != now.get(node)));
    }
    changed
}

/// The jobs of a file, run in its engine: each combination is a context of
/// its own, from [`FIRST_SESSION_CONTEXT`] on.
#[derive(Debug, Default)]
pub struct Jobs {
    list: Vec<Running>,
    /// The last context made; none yet if below [`FIRST_SESSION_CONTEXT`].
    last_context: ContextId,
    /// As of the last look: when they change, results were recomputed or
    /// cleared, and automatic jobs go over their combinations again.
    flushes: Flushes,
    /// The nodes switched off at the last look: automatic jobs which need one
    /// switched off or on again go over their combinations again.
    disabled: BTreeSet<String>,
    /// What the runs of each context were for, as the runs tab says it, of the
    /// latest contexts.
    labels: BTreeMap<ContextId, String>,
    /// Files to write which the session has not taken yet.
    outbox: Vec<ExportTask>,
    /// The last id of an [`ExportTask`] given.
    last_task: u64,
    /// Where each task not reported is: job, combination's context and the
    /// export in the job.
    pending: BTreeMap<u64, (JobId, ContextId, usize)>,
}

/// Makes the files of the exports of a combination whose targets are done in
/// `context` tasks, which `outbox` gets; an export which cannot be made fails
/// at once. The ids of those given are returned.
fn export_tasks(
    engine: &Engine,
    running: &mut Running,
    each: &Underway,
    outbox: &mut Vec<ExportTask>,
    last_task: &mut u64,
    pending: &mut BTreeMap<u64, (JobId, ContextId, usize)>,
) -> Vec<u64> {
    let Ok(resolved) = running.resolved.clone() else {
        return Vec::new();
    };
    let Some(states) = engine.node_states_in(each.context) else {
        return Vec::new();
    };
    let graph = engine.graph();
    let values = resolved.describe(each.index);
    let mut ids = Vec::new();
    for export in &resolved.exports {
        let given = &running.job.exports[export.index];
        let table = export.format.is_table();
        let result = match states.get(export.node.0) {
            Some(NodeState::Done { run, output, .. }) if table => match &output.table {
                Some(_) => Ok((*run, None)),
                None => Err("the result is no table".to_owned()),
            },
            Some(NodeState::Done { run, output, .. }) => match &output.image {
                Some(info) => Ok((*run, Some((**info).clone()))),
                None => Err(output
                    .image_error
                    .clone()
                    .unwrap_or_else(|| "the result is no image".to_owned())),
            },
            _ => Err("it has no result".to_owned()),
        };
        match result {
            Ok((run, info)) => {
                *last_task += 1;
                let plot = info
                    .as_ref()
                    .is_some_and(|i| i.figure)
                    .then(|| export.format.plot_render(given.plot))
                    .flatten();
                outbox.push(ExportTask {
                    id: *last_task,
                    job: running.job.id,
                    title: running.job.title(),
                    node: given.node.clone(),
                    run,
                    info,
                    path: resolved.path(graph, export, each.index),
                    base: running.job.base.clone(),
                    format: export.format,
                    plot,
                    confined: running.confined,
                    values: values.clone(),
                });
                pending.insert(*last_task, (running.job.id, each.context, export.index));
                ids.push(*last_task);
            }
            Err(why) => {
                let message = format!("{}: {why}", given.node);
                running.export_failed(export.index, values.clone(), message);
            }
        }
    }
    ids
}

impl Jobs {
    /// Runs `job` once (whatever its `automatic` says), with an id of its
    /// own, which is returned; or why it cannot.
    pub fn start(&mut self, engine: &Engine, job: Job) -> Result<JobId, Vec<String>> {
        self.start_as(engine, job, false)
    }

    /// Like [`Self::start`]; `confined` says that whoever asked may only
    /// write files below the root, which the files are checked against.
    pub fn start_as(
        &mut self,
        engine: &Engine,
        mut job: Job,
        confined: bool,
    ) -> Result<JobId, Vec<String>> {
        job.automatic = false;
        job.parallel = job.parallel.max(1);
        job.id = self.list.iter().map(|r| r.job.id).max().unwrap_or(0) + 1;
        let mut running = Running::new(job, engine);
        if let Err(problems) = &running.resolved {
            return Err(problems.clone());
        }
        running.confined = confined;
        let id = running.job.id;
        self.list.push(running);
        Ok(id)
    }

    /// Makes `jobs` the automatic ones. One which is there already as it is
    /// goes on where it is; one which changed starts over.
    pub fn set_automatic(&mut self, engine: &mut Engine, jobs: Vec<Job>) {
        let mut kept = Vec::new();
        for mut job in jobs {
            job.automatic = true;
            job.parallel = job.parallel.max(1);
            let same = self.list.iter().position(|r| r.job == job);
            match same {
                Some(i) => kept.push(self.list.remove(i)),
                None => kept.push(Running::new(job, engine)),
            }
        }
        // Those which go, and the old versions of those which changed.
        let ids: BTreeSet<JobId> = kept.iter().map(|r| r.job.id).collect();
        let (gone, mut list): (Vec<Running>, Vec<Running>) = std::mem::take(&mut self.list)
            .into_iter()
            .partition(|r| !r.job.from_code && (r.job.automatic || ids.contains(&r.job.id)));
        for mut running in gone {
            running.drop_contexts(engine);
        }
        list.extend(kept);
        self.list = list;
    }

    /// Makes `job` one of the automatic jobs: it replaces the automatic one of
    /// its id if there is one (and starts over if it changed), else it gets
    /// an id not used by any job. The job as it is now is returned.
    pub fn save(&mut self, engine: &mut Engine, mut job: Job) -> Job {
        job.automatic = true;
        job.parallel = job.parallel.max(1);
        let mut automatic = self.automatic();
        match automatic.iter().position(|j| j.id == job.id) {
            Some(i) if job.id != 0 => automatic[i] = job.clone(),
            _ => {
                let ids = self.list.iter().map(|r| r.job.id);
                job.id = ids.max().unwrap_or(0) + 1;
                automatic.push(job.clone());
            }
        }
        self.set_automatic(engine, automatic);
        job
    }

    /// The automatic jobs which are saved with the file (those of its code are
    /// not).
    pub fn automatic(&self) -> Vec<Job> {
        let automatic = self.list.iter().filter(|r| r.job.automatic && !r.job.from_code);
        automatic.map(|r| r.job.clone()).collect()
    }

    /// Makes `jobs`, which the file declares, the jobs of its code, found by
    /// name. One which is there as it is goes on where it is, one which
    /// changed starts over (it keeps its id), a new one gets an id not used by
    /// any job, one which is gone is ended. Those the file makes automatic
    /// start like the saved ones; the others wait to be run (see
    /// [`Self::run`]). A job with problems is listed and cannot run.
    pub fn set_code(&mut self, engine: &mut Engine, jobs: Vec<CodeJob>) {
        let (mut old, others): (Vec<Running>, Vec<Running>) =
            std::mem::take(&mut self.list).into_iter().partition(|r| r.job.from_code);
        self.list = others;
        // Ids of jobs which are gone are not given again.
        let mut last = old
            .iter()
            .chain(&self.list)
            .map(|r| r.job.id)
            .max()
            .unwrap_or(0);
        for CodeJob { mut job, problems } in jobs {
            job.from_code = true;
            job.parallel = job.parallel.max(1);
            job.scope = None;
            let found = old.iter().position(|r| r.job.name == job.name);
            let kept = found.map(|i| old.remove(i));
            job.id = match &kept {
                Some(kept) => kept.job.id,
                None => {
                    last += 1;
                    last
                }
            };
            match kept {
                Some(kept) if kept.job == job && kept.declared == problems => self.list.push(kept),
                other => {
                    if let Some(mut changed) = other {
                        changed.drop_contexts(engine);
                    }
                    let mut running = Running::declared(job, problems, engine);
                    running.idle = !running.job.automatic;
                    self.list.push(running);
                }
            }
        }
        for mut gone in old {
            gone.drop_contexts(engine);
        }
    }

    /// Whether `id` is the id of a job of the code.
    pub fn is_code(&self, id: JobId) -> bool {
        self.list.iter().any(|r| r.job.id == id && r.job.from_code)
    }

    /// Runs job `id` from its first combination, whatever it did before (an
    /// idle job of the code, a job which finished, one which is underway);
    /// `confined` as for [`Self::start_as`]. Why it cannot, if it cannot.
    pub fn run(&mut self, engine: &mut Engine, id: JobId, confined: bool) -> Result<(), Vec<String>> {
        let Some(running) = self.list.iter_mut().find(|r| r.job.id == id) else {
            return Err(vec![format!("there is no job {id}")]);
        };
        if let Err(problems) = &running.resolved {
            return Err(problems.clone());
        }
        running.drop_contexts(engine);
        running.restart();
        running.idle = false;
        running.paused = false;
        running.confined = confined;
        Ok(())
    }

    /// Has the job `id`, run once, keep `values` (as [`ScopeTree::effective`]
    /// gives them for its scope) whatever its scope has later; whether there
    /// is such a job.
    pub fn keep_values(&mut self, id: JobId, values: Vec<(Identity, Option<String>)>) -> bool {
        let found = self.list.iter_mut().find(|r| r.job.id == id);
        found.map(|r| r.frozen = values).is_some()
    }

    /// The titles of the jobs using scope `scope`: those with it as their
    /// scope, and those with none while `scope` is the main scope `main`.
    pub fn using(&self, scope: ScopeId, main: Option<ScopeId>) -> Vec<String> {
        // Those of the code run in the main scope, whichever it is, and do
        // not keep it.
        let uses = |r: &&Running| !r.job.from_code && r.job.scope.or(main) == Some(scope);
        self.list.iter().filter(uses).map(|r| r.job.title()).collect()
    }

    /// Notes the values in effect in the scope of every automatic job: when
    /// they changed, in the scope or above it (or by moving it), the job goes
    /// over its combinations again. Those its axes set do not count. Called
    /// before [`Self::advance`], with the tree as it is now.
    pub fn scopes_changed(&mut self, tree: &ScopeTree) {
        for running in self.list.iter_mut().filter(|r| r.job.automatic) {
            let Some(scope) = running.job.scope.or(tree.main_scope()) else {
                continue;
            };
            let axes: BTreeSet<Identity> = running
                .job
                .axes
                .iter()
                .map(|a| (a.label.clone(), a.ty.clone()))
                .collect();
            let mut now = tree.effective(scope);
            now.retain(|(identity, _)| !axes.contains(identity));
            match &running.seen {
                Some(seen) if *seen == now => {}
                Some(_) => {
                    running.restart();
                    running.seen = Some(now);
                }
                None => running.seen = Some(now),
            }
        }
    }

    /// Notes the values in effect again, without starting over: the tree took
    /// defaults as values of its own, which changes nothing the jobs compute
    /// with.
    pub fn scopes_copied(&mut self, tree: &ScopeTree) {
        for running in &mut self.list {
            running.seen = None;
        }
        self.scopes_changed(tree);
    }

    /// Pauses a job or has it go on; whether there is such a job.
    pub fn pause(&mut self, id: JobId, paused: bool) -> bool {
        let found = self.list.iter_mut().find(|r| r.job.id == id);
        found.map(|r| r.paused = paused).is_some()
    }

    /// Ends a job and forgets it; whether there was one. A job of the code
    /// is not forgotten (the file has it): it goes back to waiting to be run.
    pub fn cancel(&mut self, engine: &mut Engine, id: JobId) -> bool {
        let Some(i) = self.list.iter().position(|r| r.job.id == id) else {
            return false;
        };
        if self.list[i].job.from_code {
            let running = &mut self.list[i];
            running.drop_contexts(engine);
            running.restart();
            running.idle = true;
            running.paused = false;
            return true;
        }
        self.list.remove(i).drop_contexts(engine);
        true
    }

    /// After the engine was given another graph, which dropped the contexts:
    /// finds what the jobs name in it. Automatic jobs start over, others
    /// go on with what was underway.
    pub fn set_graph(&mut self, engine: &Engine) {
        self.flushes = engine.flushes().clone();
        for running in &mut self.list {
            running.resolved = Running::resolved(&running.job, &running.declared, engine);
            let underway = std::mem::take(&mut running.underway);
            if running.job.automatic {
                running.restart();
            } else {
                let again = underway.iter().filter(|u| u.pass == running.pass);
                running.retry.extend(again.map(|u| u.index));
                // A combination may be another one now.
                let total = running.total();
                running.retry.retain(|&i| i < total);
            }
        }
    }

    /// Notes which combinations are done with, drops their contexts and, if
    /// `start` and the engine has no work of the foreground, starts the next
    /// ones. Called after every change of the engine.
    pub fn advance(&mut self, engine: &mut Engine, start: bool) {
        if engine.flushes() != &self.flushes {
            let changed = flushed(&self.flushes, engine.flushes());
            self.flushes = engine.flushes().clone();
            let wide = engine.graph().all_branches();
            for running in self.list.iter_mut().filter(|r| r.job.automatic) {
                // Only what was dropped of its targets, or upstream of them.
                let Ok(resolved) = &running.resolved else {
                    continue;
                };
                if !needed(&wide, &resolved.targets).is_disjoint(&changed) {
                    running.restart();
                }
            }
        }
        if engine.disabled_nodes() != &self.disabled {
            let wide = engine.graph().all_branches();
            let changed: BTreeSet<NodeId> = (engine.disabled_nodes())
                .symmetric_difference(&self.disabled)
                .filter_map(|name| wide.nodes().iter().find(|n| &n.name == name))
                .map(|n| n.id)
                .collect();
            self.disabled = engine.disabled_nodes().clone();
            for running in self.list.iter_mut().filter(|r| r.job.automatic) {
                if let Ok(resolved) = &running.resolved
                    && !needed(&wide, &resolved.targets).is_disjoint(&changed)
                {
                    running.restart();
                }
            }
        }
        loop {
            let Self {
                list,
                outbox,
                last_task,
                pending,
                ..
            } = &mut *self;
            for running in list.iter_mut() {
                let targets = match &running.resolved {
                    Ok(resolved) => resolved.targets.clone(),
                    Err(_) => Vec::new(),
                };
                let exporting = running
                    .resolved
                    .as_ref()
                    .is_ok_and(|resolved| !resolved.exports.is_empty());
                let underway = std::mem::take(&mut running.underway);
                for mut each in underway {
                    // Done, and waiting for its files.
                    if let Some(outcome) = each.outcome.take() {
                        if each.waiting.is_empty() {
                            engine.drop_context(each.context);
                            running.note(each, outcome);
                        } else {
                            each.outcome = Some(outcome);
                            running.underway.push(each);
                        }
                        continue;
                    }
                    match settled(engine, each.context, &targets) {
                        None => running.underway.push(each),
                        Some(Ok(())) if exporting => {
                            let ids = export_tasks(
                                engine, running, &each, outbox, last_task, pending,
                            );
                            each.waiting = ids;
                            each.outcome = Some(Ok(()));
                            // Dropped by the next look, if nothing is waited for.
                            running.underway.push(each);
                        }
                        Some(outcome) => {
                            engine.drop_context(each.context);
                            running.note(each, outcome);
                        }
                    }
                }
            }
            let released = self.list.iter().any(|r| {
                r.underway
                    .iter()
                    .any(|u| u.outcome.is_some() && u.waiting.is_empty())
            });
            if !released && (!start || !self.start_next(engine)) {
                break;
            }
        }
    }

    /// The files the jobs want written, which have not been asked for before.
    /// Each is to be answered with [`Self::exported`].
    pub fn take_exports(&mut self) -> Vec<ExportTask> {
        std::mem::take(&mut self.outbox)
    }

    /// Notes what came of task `task`: the combination which waited for it
    /// goes on once all of its files are done. A file which was not written
    /// fails that export of the combination, not the job.
    pub fn exported(&mut self, task: u64, result: Result<Written, String>, held: Vec<Held>) {
        let Some((job, context, export)) = self.pending.remove(&task) else {
            return;
        };
        let Some(running) = self.list.iter_mut().find(|r| r.job.id == job) else {
            return;
        };
        let pass = running.pass;
        let Some(each) = running.underway.iter_mut().find(|u| u.context == context) else {
            return;
        };
        each.waiting.retain(|&t| t != task);
        if each.pass != pass {
            return;
        }
        match result {
            Ok(done) => {
                if let Some(status) = running.exports.get_mut(export) {
                    status.written += done.written;
                    status.unchanged += done.unchanged;
                }
                let combination = match &running.resolved {
                    Ok(resolved) => resolved.describe(each.index),
                    Err(_) => String::new(),
                };
                for file in held {
                    // A newer file for the same path replaces the older.
                    running.held.retain(|h| h.file.target != file.target);
                    running.held.push(HeldFile {
                        export,
                        combination: combination.clone(),
                        file,
                    });
                }
            }
            Err(why) => {
                let index = each.index;
                let values = match &running.resolved {
                    Ok(resolved) => resolved.describe(index),
                    Err(_) => String::new(),
                };
                let node = running.job.exports.get(export).map_or("", |e| e.node.as_str());
                let message = format!("{node}: {why}");
                running.export_failed(export, values, message);
            }
        }
    }

    /// The files of job `job` the user confirmed, taken out of the waiting
    /// ones: those of `paths` (relative to the base directory), all if `None`.
    /// Each is to be written and answered with [`Self::confirmed`].
    pub fn take_held(&mut self, job: JobId, paths: Option<&[String]>) -> Vec<Confirmed> {
        let Some(running) = self.list.iter_mut().find(|r| r.job.id == job) else {
            return Vec::new();
        };
        let wanted = |h: &HeldFile| paths.is_none_or(|p| p.contains(&h.file.path));
        let (taken, kept): (Vec<HeldFile>, Vec<HeldFile>) =
            std::mem::take(&mut running.held).into_iter().partition(wanted);
        running.held = kept;
        taken
            .into_iter()
            .map(|h| Confirmed {
                job,
                export: h.export,
                combination: h.combination,
                file: h.file,
                confined: running.confined,
                base: running.job.base.clone(),
            })
            .collect()
    }

    /// Drops the waiting files of job `job` of `paths` (all if `None`); how
    /// many.
    pub fn discard_held(&mut self, job: JobId, paths: Option<&[String]>) -> usize {
        let Some(running) = self.list.iter_mut().find(|r| r.job.id == job) else {
            return 0;
        };
        let before = running.held.len();
        running
            .held
            .retain(|h| !paths.is_none_or(|p| p.contains(&h.file.path)));
        before - running.held.len()
    }

    /// Notes what came of writing a [`Confirmed`] file.
    pub fn confirmed(&mut self, confirmed: &Confirmed, result: Result<Written, String>) {
        let Some(running) = self.list.iter_mut().find(|r| r.job.id == confirmed.job) else {
            return;
        };
        match result {
            Ok(done) => {
                if let Some(status) = running.exports.get_mut(confirmed.export) {
                    status.written += done.written;
                    status.unchanged += done.unchanged;
                }
            }
            Err(why) => {
                let node = running
                    .job
                    .exports
                    .get(confirmed.export)
                    .map_or("", |e| e.node.as_str());
                let message = format!("{node}: {why}");
                let combination = confirmed.combination.clone();
                running.export_failed(confirmed.export, combination, message);
            }
        }
    }

    /// Starts what may be started; whether anything was.
    fn start_next(&mut self, engine: &mut Engine) -> bool {
        let mut started = false;
        for running in &mut self.list {
            let parallel = running.job.parallel.max(1) as usize;
            while !running.paused && !running.idle && running.underway.len() < parallel {
                // Not in the middle of what the user does.
                if engine.foreground_busy() {
                    return started;
                }
                let Ok(resolved) = &running.resolved else {
                    break;
                };
                let resolved = resolved.clone();
                let Some(index) = running.take_next() else {
                    break;
                };
                let context = FIRST_SESSION_CONTEXT.max(self.last_context + 1);
                self.last_context = context;
                // What the scope had when a job run once started stays, whatever
                // it has later; the axes come over it.
                let mut values: BTreeMap<ParamKey, Option<String>> = BTreeMap::new();
                if !running.frozen.is_empty() {
                    let keys = engine.graph().parameter_keys();
                    let identities: BTreeMap<Identity, ParamKey> = keys
                        .into_iter()
                        .map(|key| (engine.parameter_identity(key), key))
                        .collect();
                    for (identity, text) in &running.frozen {
                        if let Some(&key) = identities.get(identity)
                            && engine.fits(key, text)
                        {
                            values.insert(key, text.clone());
                        }
                    }
                }
                for (key, value) in resolved.combination(index) {
                    values.insert(key, Some(value));
                }
                let underway = Underway {
                    context,
                    index,
                    pass: running.pass,
                    waiting: Vec::new(),
                    outcome: None,
                };
                let confirmed = resolved.confirmed.clone();
                // Below its scope, whose values it takes for the others.
                let parent = match running.job.scope {
                    Some(scope) => ScopeTree::context(scope),
                    None => engine.main(),
                };
                match engine.set_context(context, parent, values, Priority::Background, confirmed) {
                    Ok(()) => {
                        let graph = engine.graph();
                        let names = resolved.targets.iter();
                        let names = names.filter_map(|&t| Some(graph.node(t)?.name.clone()));
                        engine.set_demand_in(context, &names.collect());
                        running.underway.push(underway);
                        let label =
                            format!("{}: {}", running.job.title(), resolved.describe(index));
                        self.labels.insert(context, label);
                        while self.labels.len() > MAX_LABELS {
                            self.labels.pop_first();
                        }
                    }
                    Err(why) => running.note(underway, Err(why)),
                }
                started = true;
            }
        }
        started
    }

    /// What the runs started in `context` were for: the job and its
    /// combination, if it is one of a job.
    pub fn label(&self, context: ContextId) -> Option<&str> {
        self.labels.get(&context).map(String::as_str)
    }

    /// How the jobs stand.
    pub fn statuses(&self) -> Vec<JobStatus> {
        self.list
            .iter()
            .map(|running| {
                let (problems, broken) = match &running.resolved {
                    Ok(resolved) => (resolved.warnings.clone(), false),
                    Err(problems) => (problems.clone(), true),
                };
                let current = match &running.resolved {
                    Ok(resolved) => running
                        .underway
                        .iter()
                        .filter(|u| u.pass == running.pass)
                        .map(|u| resolved.describe(u.index))
                        .collect(),
                    Err(_) => Vec::new(),
                };
                JobStatus {
                    job: running.job.clone(),
                    total: running.total(),
                    done: running.done,
                    failed: running.failed,
                    failures: running.failures.clone(),
                    paused: running.paused,
                    current,
                    problems,
                    broken,
                    exports: running
                        .exports
                        .iter()
                        .enumerate()
                        .map(|(i, status)| ExportStatus {
                            pending: running.held.iter().filter(|h| h.export == i).count() as u64,
                            ..status.clone()
                        })
                        .collect(),
                    export_failures: running.export_failures.clone(),
                    pending: running
                        .held
                        .iter()
                        .map(|h| PendingFile {
                            node: running.job.exports[h.export].node.clone(),
                            path: h.file.path.clone(),
                            combination: h.combination.clone(),
                        })
                        .collect(),
                    scope: None,
                    idle: running.idle,
                }
            })
            .collect()
    }

    /// Whether there are jobs.
    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }
}

#[cfg(test)]
mod tests;
