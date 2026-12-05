//! What the core knows of plugins (see `docs/plugins.md`): integrations such as
//! `gstreamer`, which live in crates of their own. A plugin has a pure half here,
//! which `plexure-ext` registers at start-up, an egui half in `plexure-ui`
//! (`UiPlugin`) and a Python half in the worker (`plexure/ext/NAME`). The core
//! names none of them: what passes between the halves is JSON in the envelope of
//! [`PluginQuery`] and [`PluginReply`].

use crate::protocol::RunId;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::sync::Mutex;

/// A return annotation which is a result of a plugin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Claim {
    /// How the annotation appears in graphs (`module.Class`).
    pub annotation: &'static str,
    /// The `__qualname__` of the class, which other libraries may use too.
    pub class: &'static str,
    /// The first component of its `__module__`...
    pub module_root: &'static str,
    /// ... and what the module ends with (empty for any).
    pub module_suffix: &'static str,
    /// It is shown in a tab of its own kind: `false`; or in the tab of an
    /// interactive plot, which the plugin draws the frames of: `true`.
    pub plot: bool,
}

impl Claim {
    /// Whether a class of this name and module is the one.
    pub fn matches(&self, class: &str, module: &str) -> bool {
        self.class == class
            && module.split('.').next() == Some(self.module_root)
            && module.ends_with(self.module_suffix)
    }
}

/// What a plugin's views ask the session of the worker, for the command line.
pub trait ShowHost {
    /// Asks the worker of the file shown, waiting for the answer.
    fn ask(&self, op: &str, payload: Json) -> Result<Json, String>;
}

/// The half of a plugin which needs no UI and no worker.
pub trait Plugin: Send + Sync {
    /// The name by which everything of it is addressed: `gstreamer`.
    fn name(&self) -> &'static str;

    /// Which return annotations are results it shows.
    fn claims(&self) -> &'static [Claim];

    /// Whether setters of nodes returning this take no part in the order of
    /// the graph: they are feedback (see `EdgeKind::Feedback`).
    fn feedback(&self, _returns: &str) -> bool {
        false
    }

    /// What a result of the plugin is called in reports (`pipeline`), if there
    /// is something to look at of it: `entry` is what the plugin said.
    fn view_label(&self, _entry: &Json) -> Option<&'static str> {
        Some(self.name())
    }

    /// Lines about a result, from what the plugin put in `Output::plugin`: what
    /// is wrong with it.
    fn notes(&self, _entry: &Json) -> Vec<String> {
        Vec::new()
    }

    /// What `plexure show` shows of the result of `run`, of which the plugin
    /// said `entry` (in `Output::plugin`): `None` if it has nothing to show of
    /// it. `options` are the `--option key=value` of the command.
    fn content(
        &self,
        _host: &dyn ShowHost,
        _run: RunId,
        _entry: &Json,
        _options: &BTreeMap<String, String>,
    ) -> Option<Result<Json, String>> {
        None
    }

    /// Text for what [`Plugin::content`] returned.
    fn render(&self, _content: &Json, _full: bool) -> Result<String, String> {
        Err("this plugin shows nothing as text".into())
    }
}

static REGISTRY: Mutex<Vec<&'static dyn Plugin>> = Mutex::new(Vec::new());

/// Makes plugins known, those which are not already. Called by whoever starts
/// the program (see `plexure-ext`), before graphs are read.
pub fn register(plugins: &[&'static dyn Plugin]) {
    let mut known = REGISTRY.lock().unwrap_or_else(|e| e.into_inner());
    for plugin in plugins {
        if known.iter().all(|p| p.name() != plugin.name()) {
            known.push(*plugin);
        }
    }
}

/// All plugins.
pub fn all() -> Vec<&'static dyn Plugin> {
    REGISTRY.lock().unwrap_or_else(|e| e.into_inner()).clone()
}

/// The plugin of this name.
pub fn get(name: &str) -> Option<&'static dyn Plugin> {
    all().into_iter().find(|p| p.name() == name)
}

/// The plugin and claim for a return annotation.
pub fn claimed(annotation: &str) -> Option<(&'static dyn Plugin, Claim)> {
    all().into_iter().find_map(|plugin| {
        let claim = plugin
            .claims()
            .iter()
            .find(|c| c.annotation == annotation)?;
        Some((plugin, *claim))
    })
}

/// Whether a plugin claims a class of this name, whatever its module.
pub fn claims_class(class: &str) -> Option<Claim> {
    all()
        .into_iter()
        .find_map(|plugin| plugin.claims().iter().find(|c| c.class == class).copied())
}

/// The plugin and claim for a class of a module, as Python names them.
pub fn claimed_class(class: &str, module: &str) -> Option<(&'static dyn Plugin, Claim)> {
    all().into_iter().find_map(|plugin| {
        let claim = plugin.claims().iter().find(|c| c.matches(class, module))?;
        Some((plugin, *claim))
    })
}

/// Whether this is feedback, going by what the node returns.
pub fn feedback(returns: &str) -> bool {
    all().iter().any(|p| p.feedback(returns))
}

/// The name of a plugin which is built in; read from a graph, it is looked up.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PluginName(&'static str);

impl PluginName {
    /// `None` if there is no such plugin.
    pub fn new(name: &str) -> Option<Self> {
        get(name).map(|plugin| Self(plugin.name()))
    }

    pub fn as_str(self) -> &'static str {
        self.0
    }
}

impl Serialize for PluginName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.0)
    }
}

impl<'de> Deserialize<'de> for PluginName {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let name = String::deserialize(deserializer)?;
        Self::new(&name).ok_or_else(|| {
            serde::de::Error::custom(format!("plugin `{name}` is not built into this plexure"))
        })
    }
}

/// What a view of a plugin asks the worker of the file shown.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginQuery {
    pub plugin: String,
    /// What the plugin is asked to do; its own words.
    pub op: String,
    #[serde(default)]
    pub payload: Json,
}

/// What the worker answered: JSON, and bytes of binary data which follow.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginReply {
    pub content: Result<Json, String>,
    #[serde(skip)]
    pub data: Vec<u8>,
}

impl PluginReply {
    pub fn failed(error: impl Into<String>) -> Self {
        Self {
            content: Err(error.into()),
            data: Vec::new(),
        }
    }

    /// For HTTP: the length of the JSON (4 bytes, little endian), the JSON, the
    /// data.
    pub fn into_bytes(self) -> Vec<u8> {
        let json = serde_json::to_vec(&self.content).unwrap_or_default();
        let mut bytes = Vec::with_capacity(4 + json.len() + self.data.len());
        bytes.extend((json.len() as u32).to_le_bytes());
        bytes.extend(json);
        bytes.extend(self.data);
        bytes
    }

    /// The inverse of [`Self::into_bytes`].
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, String> {
        let (length, rest) = bytes
            .split_first_chunk::<4>()
            .ok_or("the answer is cut short")?;
        let length = u32::from_le_bytes(*length) as usize;
        if rest.len() < length {
            return Err("the answer is cut short".into());
        }
        let (json, data) = rest.split_at(length);
        Self::from_parts(json, data.to_vec())
    }

    /// [`Self::from_bytes`] given the JSON and the data after it.
    pub fn from_parts(header: &[u8], data: Vec<u8>) -> Result<Self, String> {
        let content = serde_json::from_slice(header).map_err(|e| e.to_string())?;
        Ok(Self { content, data })
    }
}

/// A query with its answer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginData {
    pub query: PluginQuery,
    pub reply: PluginReply,
}

/// Asks the workers of all files a session keeps, shown or not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAllQuery {
    pub plugin: String,
    pub op: String,
    #[serde(default)]
    pub payload: Json,
    /// A file (named as sessions are) which is sent this payload instead.
    #[serde(default)]
    pub target: Option<(String, Json)>,
}

/// What the worker of one file answered.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileReply {
    pub file: String,
    /// The file is the one shown.
    pub shown: bool,
    /// The names of the nodes of its graph, which answers may number.
    pub nodes: Vec<String>,
    pub content: Result<Json, String>,
}

/// A [`PluginAllQuery`] with its answer.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PluginAllData {
    pub query: PluginAllQuery,
    pub content: Result<Vec<FileReply>, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn replies_go_through_bytes() {
        let reply = PluginReply {
            content: Ok(serde_json::json!({"a": 1})),
            data: vec![1, 2, 3],
        };
        assert_eq!(
            PluginReply::from_bytes(&reply.clone().into_bytes()),
            Ok(reply)
        );
        assert!(PluginReply::from_bytes(&[9, 0, 0, 0, 1]).is_err());
    }

    #[test]
    fn claims_match_classes() {
        let claim = Claim {
            annotation: "acme.Widget",
            class: "Widget",
            module_root: "acme",
            module_suffix: ".gadgets",
            plot: false,
        };
        assert!(claim.matches("Widget", "acme.repository.gadgets"));
        assert!(!claim.matches("Widget", "other.gadgets"));
        assert!(!claim.matches("Gizmo", "acme.repository.gadgets"));
    }
}
