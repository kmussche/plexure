//! Results kept in a database for nodes with `db`: which table a node has, what
//! its rows hold, why there may be none, and which file it is. Reading and writing
//! it is for the frontend (see [`Results`]).

use crate::cache::{Key, Value};
use crate::graph::{Binding, Graph, NodeId, ParamKey};
use crate::value::{Choices, ValueType};
use serde_json::{Value as Json, json};
use std::collections::{BTreeMap, HashSet};
use std::fmt::Debug;

/// A value as the database holds it.
#[derive(Clone, Debug, PartialEq)]
pub enum Cell {
    Int(i64),
    Real(f64),
    Text(String),
}

/// The declared type of a column.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ColumnType {
    Integer,
    Real,
    Text,
}

impl ColumnType {
    pub fn sql(self) -> &'static str {
        match self {
            Self::Integer => "INTEGER",
            Self::Real => "REAL",
            Self::Text => "TEXT",
        }
    }

    fn of(ty: ValueType) -> Self {
        match ty {
            ValueType::Float => Self::Real,
            ValueType::Int | ValueType::Bool => Self::Integer,
            ValueType::Str => Self::Text,
        }
    }
}

/// A column which says what a result is of.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Column {
    pub name: String,
    pub ty: ColumnType,
}

/// The column of the result.
pub const RESULT: &str = "result";

/// What fills a column of a [`Table`].
#[derive(Clone, Debug, PartialEq, Eq)]
enum Source {
    /// The value of a parameter.
    Parameter {
        key: ParamKey,
        label: String,
        choices: Option<Choices>,
    },
    /// The version of a node upstream, which is the same for all rows.
    Version(String),
}

/// The table of one version of a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Table {
    pub name: String,
    /// Those which a result is found by.
    pub columns: Vec<Column>,
    sources: Vec<Source>,
    /// The type of the results.
    pub result: ValueType,
    /// What the node and everything upstream of it are made of.
    pub fingerprint: String,
}

impl Table {
    pub fn result_type(&self) -> ColumnType {
        ColumnType::of(self.result)
    }

    /// The values of [`Self::columns`] for `key`; why such a result cannot be
    /// stored otherwise.
    pub fn row(&self, key: &Key) -> Result<Vec<Cell>, String> {
        let values: BTreeMap<ParamKey, &Value> =
            key.0.iter().map(|(param, value)| (*param, value)).collect();
        self.sources
            .iter()
            .map(|source| {
                let (param, label, choices) = match source {
                    Source::Version(version) => return Ok(Cell::Text(version.clone())),
                    Source::Parameter {
                        key,
                        label,
                        choices,
                    } => (key, label, choices),
                };
                let value = values
                    .get(param)
                    .ok_or_else(|| format!("`{label}` has no value"))?;
                Ok(match value {
                    Value::Float(bits) => match f64::from_bits(*bits) {
                        number if number.is_nan() => return Err(format!("`{label}` is NaN")),
                        number => Cell::Real(number),
                    },
                    Value::Int(digits) => Cell::Int(
                        digits
                            .parse()
                            .map_err(|_| format!("`{label}` does not fit in 64 bits"))?,
                    ),
                    Value::Bool(value) => Cell::Int((*value).into()),
                    Value::Str(text) => Cell::Text(text.clone()),
                    Value::Choice(indices) => {
                        let choices = choices.as_ref();
                        let choices =
                            choices.ok_or_else(|| format!("`{label}` has no choices"))?;
                        Cell::Text(choices.text(indices))
                    }
                })
            })
            .collect()
    }

    /// What to store for a result the worker says is `text`.
    pub fn cell(&self, text: &str) -> Result<Cell, String> {
        let wrong = || format!("the result `{text}` cannot be stored");
        Ok(match self.result {
            ValueType::Float => match text.parse::<f64>().map_err(|_| wrong())? {
                number if number.is_nan() => return Err("the result is NaN".into()),
                number => Cell::Real(number),
            },
            ValueType::Int => Cell::Int(
                text.parse()
                    .map_err(|_| "the result does not fit in 64 bits")?,
            ),
            ValueType::Bool => Cell::Int((text == "true").into()),
            ValueType::Str => Cell::Text(text.into()),
        })
    }

    /// A stored result as the worker converts it back.
    pub fn text(&self, cell: &Cell) -> Result<String, String> {
        Ok(match (self.result, cell) {
            (ValueType::Float, Cell::Real(number)) => format!("{number:?}"),
            (ValueType::Int, Cell::Int(number)) => number.to_string(),
            (ValueType::Bool, Cell::Int(number @ (0 | 1))) => (*number == 1).to_string(),
            (ValueType::Str, Cell::Text(text)) => text.clone(),
            _ => return Err("a stored result is not of the annotated type".into()),
        })
    }
}

/// Where results are kept, as the frontend has it.
pub trait Results: Debug + Send {
    /// The result stored for `row` (see [`Table::row`]).
    fn load(&mut self, table: &Table, row: &[Cell]) -> Result<Option<Cell>, String>;
    /// Stores a result, replacing what there was for `row`.
    fn save(&mut self, table: &Table, row: &[Cell], result: &Cell) -> Result<(), String>;
    /// Removes all rows.
    fn clear(&mut self, table: &Table) -> Result<(), String>;
}

/// The database of a loaded file.
#[derive(Debug)]
pub struct Database {
    pub results: Box<dyn Results>,
    /// The tables of the `db` nodes, or why one keeps nothing.
    pub tables: BTreeMap<NodeId, Result<Table, String>>,
}

/// A part of the name of a table or column: SQLite ignores the case of those, and
/// `@` separates parts.
fn encode(part: &str) -> String {
    part.chars()
        .map(|c| match c {
            'A'..='Z' | '%' | '@' => format!("%{:02x}", u32::from(c)),
            _ => c.to_string(),
        })
        .collect()
}

/// The first of `names` which is there more than once.
fn repeated<'a>(names: impl IntoIterator<Item = &'a str>) -> Option<&'a str> {
    let mut seen = HashSet::new();
    names.into_iter().find(|name| !seen.insert(*name))
}

/// The table of `node`, a `db` node of the script at `script` (in its repository,
/// or its full path); `Err` says why it has none.
pub fn table(graph: &Graph, id: NodeId, script: &str) -> Result<Table, String> {
    let node = graph.node(id).ok_or("there is no such node")?;
    let version = node.storage.version.as_deref().ok_or("it has no version")?;
    let result = ValueType::from_annotation(&node.returns).ok_or_else(|| {
        format!(
            "the return annotation is `{}`, not float, int, bool or str",
            node.returns
        )
    })?;
    if graph.nodes.iter().filter(|n| n.name == node.name).count() > 1 {
        return Err(format!(
            "another node of the file is also named `{}`",
            node.name
        ));
    }
    let upstream: Vec<_> = graph
        .upstream_nodes(id)
        .into_iter()
        .filter_map(|n| graph.node(n))
        .collect();
    if let Some(name) = repeated(upstream.iter().map(|n| n.name.as_str())) {
        return Err(format!("two nodes upstream are named `{name}`"));
    }
    let params = graph.parameter_set(id);
    for &key in &params {
        if let ParamKey::Explicit { parameter } = key
            && graph.parameter(parameter).is_some_and(|p| p.name.is_none())
        {
            return Err(format!(
                "`{}` upstream has no name: give it one with Parameter(type, name=...)",
                graph.parameter_label(key)
            ));
        }
    }
    let labels: Vec<String> = params.iter().map(|&k| graph.parameter_label(k)).collect();
    if let Some(name) = repeated(labels.iter().map(String::as_str)) {
        return Err(format!("two parameters upstream are named `{name}`"));
    }

    // The node and everything upstream of it, in an order of their own.
    let mut nodes: Vec<_> = upstream.iter().copied().chain([node]).collect();
    nodes.sort_by(|a, b| a.name.cmp(&b.name));
    let mut made_of = Vec::new();
    for n in &nodes {
        let mut inputs = Vec::new();
        for (i, input) in n.inputs.iter().enumerate() {
            let bound = match input.binding {
                Binding::Node { node } => {
                    json!({"node": graph.node(node).map(|n| n.name.as_str())})
                }
                Binding::Parameter { parameter } => json!({
                    "parameter": graph.parameter(parameter).map(|p| p.display_name())
                }),
                Binding::Implicit => Json::Null,
            };
            // What the function gets which no column says.
            let fixed = graph
                .input_parameter(n.id, i)
                .is_some_and(|key| graph.parameter_kind(key).is_none());
            let default = match input.default.as_ref().filter(|_| fixed) {
                None => Json::Null,
                Some(default) => Json::String(default.repr.clone().ok_or_else(|| {
                    format!(
                        "the default of `{}.{}` cannot be compared: only None, bool, int, \
                         float, str, bytes, enum members and tuples of these can",
                        n.name, input.name
                    )
                })?),
            };
            inputs.push(json!({"name": input.name, "bound": bound, "default": default}));
        }
        inputs.sort_by_key(|input| input["name"].to_string());
        made_of.push(json!({"node": n.name, "inputs": inputs}));
    }

    let mut columns = Vec::new();
    let mut sources = Vec::new();
    for (&key, label) in params.iter().zip(labels) {
        let (ty, choices) = match graph.parameter_kind(key) {
            Some(crate::value::Kind::Value(ty)) => (ColumnType::of(ty), None),
            Some(crate::value::Kind::Choice(choices)) => {
                (ColumnType::Text, Some(choices.clone()))
            }
            None => continue,
        };
        columns.push(Column {
            name: format!("p:{}", encode(&label)),
            ty,
        });
        sources.push(Source::Parameter {
            key,
            label,
            choices,
        });
    }
    for n in &nodes {
        if n.id != id
            && let Some(version) = &n.storage.version
        {
            columns.push(Column {
                name: format!("v:{}", encode(&n.name)),
                ty: ColumnType::Text,
            });
            sources.push(Source::Version(version.clone()));
        }
    }
    Ok(Table {
        name: format!(
            "{}@{}@{}",
            encode(script),
            encode(&node.name),
            encode(version)
        ),
        columns,
        sources,
        result,
        fingerprint: Json::Array(made_of).to_string(),
    })
}

/// The nodes upstream of `node` without a version: changes to their code are not
/// noticed.
pub fn unversioned(graph: &Graph, node: NodeId) -> Vec<&str> {
    graph
        .upstream_nodes(node)
        .into_iter()
        .filter_map(|n| graph.node(n))
        .filter(|n| n.storage.version.is_none())
        .map(|n| n.name.as_str())
        .collect()
}

/// The URL of the `origin` remote in the text of a git configuration.
pub fn origin_url(config: &str) -> Option<String> {
    let mut origin = false;
    let mut url = None;
    for line in config.lines().map(str::trim) {
        if let Some(section) = line.strip_prefix('[') {
            let section = section.split(']').next().unwrap_or_default();
            let (name, sub) = section.split_once(' ').unwrap_or((section, ""));
            origin = name.eq_ignore_ascii_case("remote") && sub.trim() == "\"origin\"";
        } else if origin
            && let Some((name, value)) = line.split_once('=')
            && name.trim().eq_ignore_ascii_case("url")
        {
            let value = value.trim().trim_matches('"');
            url = Some(value.to_owned()).filter(|v| !v.is_empty());
        }
    }
    url
}

/// The same for all ways of writing the URL of a repository: its host and path,
/// without how it is reached and who reaches it.
pub fn normalize_url(url: &str) -> String {
    let (host, path) = if let Some((scheme, rest)) = url.split_once("://") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        if scheme.eq_ignore_ascii_case("file") {
            ("", path)
        } else {
            let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
            // Without the port, which differs between HTTPS and SSH.
            let host = match host.strip_prefix('[') {
                Some(v6) => v6.split(']').next().unwrap_or_default(),
                None => host.split(':').next().unwrap_or_default(),
            };
            (host, path)
        }
    } else {
        // `user@host:path`, as long as no `/` comes before the colon.
        match url.split_once(':') {
            Some((authority, path)) if !authority.contains('/') => {
                let host = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
                (host, path)
            }
            // A directory.
            _ => ("", url),
        }
    };
    let path = path.trim_matches('/');
    let path = path.strip_suffix(".git").unwrap_or(path);
    format!("{}/{}", host.to_lowercase(), path.trim_end_matches('/'))
}

/// The name of the database file for what `identity` says: readable, as far as
/// it goes, and different for every identity.
pub fn file_name(identity: &str) -> String {
    const READABLE: usize = 80;
    // FNV-1a, which stays the same.
    let hash = identity.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3)
    });
    let plain: String = identity
        .chars()
        .map(|c| match c {
            'a'..='z' | 'A'..='Z' | '0'..='9' | '.' | '-' => c,
            _ => '_',
        })
        .collect();
    // The end says most.
    let end = &plain[plain.len().saturating_sub(READABLE)..];
    let end = end.trim_start_matches(['_', '.', '-']);
    format!("{end}-{hash:016x}.sqlite3")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::{DefaultValue, Input, Storage};

    fn input(name: &str, ty: &str, binding: Binding) -> Input {
        Input {
            name: name.into(),
            ty: ty.into(),
            binding,
            default: None,
            choices: None,
        }
    }

    fn versioned(version: &str) -> Storage {
        Storage {
            db: true,
            version: Some(version.into()),
            ..Storage::default()
        }
    }

    /// `Load(Scale)` with a version, and `total(load, n, other: list = ...)`.
    fn graph() -> Graph {
        let mut g = Graph::new();
        let scale = g.add_parameter("float", Some("Scale".into()));
        let x = input("x", "float", Binding::Parameter { parameter: scale });
        let load = g.add_node("Load", None, vec![x], "float").unwrap();
        g.set_storage(load, versioned("v@1"));
        let mut other = input("other", "list", Binding::Implicit);
        other.default = Some(DefaultValue {
            text: None,
            repr: Some("(1, 2)".into()),
        });
        let inputs = vec![
            input("data", "float", Binding::Node { node: load }),
            input("n", "int", Binding::Implicit),
            other,
        ];
        let total = g.add_node("total", None, inputs, "int").unwrap();
        g.set_storage(total, versioned("2"));
        g
    }

    const TOTAL: NodeId = NodeId(1);

    #[test]
    fn a_table_has_the_parameters_and_versions_upstream() {
        let g = graph();
        let table = table(&g, TOTAL, "src/My.py").unwrap();
        assert_eq!(table.name, "src/%4dy.py@total@2");
        let columns: Vec<_> = table
            .columns
            .iter()
            .map(|c| (c.name.as_str(), c.ty))
            .collect();
        assert_eq!(
            columns,
            [
                ("p:%53cale", ColumnType::Real),
                ("p:total.n", ColumnType::Integer),
                ("v:%4coad", ColumnType::Text),
            ]
        );
        assert_eq!(table.result_type(), ColumnType::Integer);
        assert!(table.fingerprint.contains("(1, 2)"));
        assert_eq!(unversioned(&g, TOTAL), [] as [&str; 0]);

        let key = |scale: &str, n: &str| {
            Key::of(&g, TOTAL, |param| match param {
                ParamKey::Explicit { .. } => Some(scale),
                _ => Some(n),
            })
            .unwrap()
        };
        assert_eq!(
            table.row(&key("1", "+3")),
            Ok(vec![Cell::Real(1.0), Cell::Int(3), Cell::Text("v@1".into())])
        );
        assert!(table.row(&key("nan", "3")).unwrap_err().contains("NaN"));
        let huge = table.row(&key("1", "99999999999999999999"));
        assert!(huge.unwrap_err().contains("64 bits"));
    }

    #[test]
    fn the_fingerprint_is_of_names_bindings_and_fixed_defaults() {
        let fingerprint = |g: &Graph| table(g, TOTAL, "a.py").unwrap().fingerprint;
        let old = fingerprint(&graph());
        let mut g = graph();
        g.nodes[1].doc = Some("other".into());
        g.nodes[1].returns = "float".into();
        g.nodes[0].storage = versioned("9");
        // The default of what can be given a value is not part of it.
        g.nodes[1].inputs[1].default = Some(DefaultValue {
            text: Some("1".into()),
            repr: None,
        });
        assert_eq!(fingerprint(&g), old);
        let mut g = graph();
        g.nodes[0].inputs[0].name = "y".into();
        assert_ne!(fingerprint(&g), old);
        let mut g = graph();
        g.nodes[1].inputs[2].default = None;
        assert_ne!(fingerprint(&g), old);
    }

    #[test]
    fn says_why_a_node_has_no_table() {
        let why = |change: &dyn Fn(&mut Graph)| {
            let mut g = graph();
            change(&mut g);
            table(&g, TOTAL, "a.py").unwrap_err()
        };
        let has = |reason: String, part: &str| assert!(reason.contains(part), "{reason}");
        has(why(&|g| g.nodes[1].returns = "list".into()), "annotation");
        has(why(&|g| g.parameters[0].name = None), "no name");
        has(
            why(&|g| g.parameters[0].name = Some("total.n".into())),
            "two parameters",
        );
        has(why(&|g| g.nodes[0].name = "total".into()), "another node");
        has(
            why(&|g| {
                g.add_node("Load", None, vec![], "int").unwrap();
                let again = input("again", "int", Binding::Node { node: NodeId(2) });
                g.nodes[1].inputs.push(again);
            }),
            "two nodes upstream",
        );
        has(
            why(&|g| g.nodes[1].inputs[2].default.as_mut().unwrap().repr = None),
            "`total.other`",
        );
    }

    #[test]
    fn results_are_converted_both_ways() {
        let mut g = graph();
        let mut of = |returns: &str| {
            g.nodes[1].returns = returns.into();
            table(&g, TOTAL, "a.py").unwrap()
        };
        let float = of("float");
        for text in ["1.5", "-0.0", "inf", "1e+300", "3.0"] {
            let cell = float.cell(text).unwrap();
            let back: f64 = float.text(&cell).unwrap().parse().unwrap();
            assert_eq!(back, text.parse::<f64>().unwrap());
        }
        assert!(float.cell("nan").unwrap_err().contains("NaN"));
        assert!(float.text(&Cell::Text("1".into())).is_err());
        let int = of("int");
        assert_eq!(int.cell("-5"), Ok(Cell::Int(-5)));
        assert!(int.cell("9223372036854775808").is_err());
        let boolean = of("bool");
        assert_eq!(boolean.cell("true"), Ok(Cell::Int(1)));
        assert_eq!(boolean.text(&Cell::Int(0)), Ok("false".into()));
        assert!(boolean.text(&Cell::Int(2)).is_err());
        let string = of("str");
        assert_eq!(string.cell(""), Ok(Cell::Text(String::new())));
    }

    #[test]
    fn ways_of_writing_a_repository_agree() {
        for url in [
            "https://example.org/Group/repo.git",
            "https://user:secret@Example.org:8443/Group/repo/",
            "ssh://git@example.org:2222/Group/repo.git",
            "git@example.org:Group/repo.git",
            "git://example.org/Group/repo",
        ] {
            assert_eq!(normalize_url(url), "example.org/Group/repo", "{url}");
        }
        assert_eq!(normalize_url("/srv/git/repo.git"), "/srv/git/repo");
        assert_eq!(normalize_url("file:///srv/git/repo.git"), "/srv/git/repo");
        assert_eq!(normalize_url("ssh://git@[::1]:22/repo"), "::1/repo");
    }

    #[test]
    fn reads_the_origin_of_a_git_configuration() {
        let config = "[core]\n\turl = no\n[remote \"upstream\"]\n\turl = other\n\
                      [remote \"origin\"]\n\turl = git@example.org:a/b\n\
                      \tfetch = +refs/*\n[branch \"main\"]\n";
        assert_eq!(origin_url(config).as_deref(), Some("git@example.org:a/b"));
        assert_eq!(origin_url("[remote \"upstream\"]\nurl = x\n"), None);
    }

    #[test]
    fn file_names_are_safe_and_tell_identities_apart() {
        let a = file_name("example.org/a/b:dir/script.py");
        assert!(a.starts_with("example.org_a_b_dir_script.py-"), "{a}");
        assert!(a.ends_with(".sqlite3"));
        assert_ne!(a, file_name("example.org/a/b/dir/script.py"));
        let long = file_name(&"/é".repeat(500));
        assert!(long.len() < 120 && !long.contains('/'), "{long}");
    }
}
