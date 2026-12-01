//! GStreamer pipelines (a spike). The pipeline a node returns stays in the Python
//! worker (`_pipeline.py`): a UI asks what it is like and tells it what to do with
//! a [`PipelineQuery`], again and again while it is in view. Nothing of the video
//! or audio comes to plexure.

use crate::protocol::RunId;
use serde::{Deserialize, Serialize};

/// How a return annotation of a `Gst.Pipeline` appears in the graph.
pub const GST_PIPELINE: &str = "Gst.Pipeline";

/// What is said about a result which is a pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineInfo {
    /// Elements which are not bins.
    pub elements: u32,
}

/// Something to do with a pipeline.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "snake_case")]
pub enum PipelineAction {
    Play,
    Pause,
    /// To the NULL state, which frees what it holds.
    Stop,
    /// Sets a property of an element from text, as `gst-launch-1.0` takes it.
    Set {
        element: String,
        property: String,
        value: String,
    },
}

/// Asks what the pipeline a run returned is like, after doing `action`.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipelineQuery {
    pub run: RunId,
    /// The element whose properties are wanted, by its path.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub element: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub action: Option<PipelineAction>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PipelineState {
    #[default]
    Null,
    Ready,
    Paused,
    Playing,
}

/// An element which is not a bin: bins are only named.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Element {
    /// The names of the bins around it and its own, joined by `/`.
    pub path: String,
    /// What it is, such as `videotestsrc`.
    pub factory: String,
    /// The names of its sink and source pads.
    pub sinks: Vec<String>,
    pub sources: Vec<String>,
}

/// From a source pad to a sink pad, through the ghost pads of bins.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Link {
    /// Index of the element.
    pub from: usize,
    pub from_pad: String,
    pub to: usize,
    pub to_pad: String,
    /// What was negotiated, once it is.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caps: Option<String>,
}

/// How a property is entered.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PropertyKind {
    #[default]
    Text,
    Bool,
    /// One of [`Property::choices`].
    Choice,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Property {
    pub name: String,
    /// Name of its GType.
    pub ty: String,
    /// As text; `None` if it is not readable or not set.
    pub value: Option<String>,
    pub writable: bool,
    #[serde(default)]
    pub kind: PropertyKind,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    /// What it is for, said by the element.
    #[serde(default)]
    pub blurb: String,
}

/// What a pipeline is like now.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Pipeline {
    pub state: PipelineState,
    /// The state it is on its way to.
    #[serde(default)]
    pub pending: Option<PipelineState>,
    pub elements: Vec<Element>,
    pub links: Vec<Link>,
    /// Those of [`PipelineQuery::element`], if it is there.
    #[serde(default)]
    pub properties: Option<Vec<Property>>,
    /// The latest errors, warnings and the like of its bus.
    #[serde(default)]
    pub messages: Vec<String>,
    /// Seconds into the stream, and how long that is, if the pipeline knows.
    #[serde(default)]
    pub position: Option<f64>,
    #[serde(default)]
    pub duration: Option<f64>,
    /// Why the action was refused.
    #[serde(default)]
    pub refused: Option<String>,
}

impl Pipeline {
    /// For each element, the longest chain of links which leads to it: its
    /// column in a drawing. Links closing a cycle do not count.
    pub fn columns(&self) -> Vec<usize> {
        let mut columns = vec![0; self.elements.len()];
        // Longest paths by relaxing; the bound ends cycles.
        for _ in 0..self.elements.len() {
            let mut changed = false;
            for link in &self.links {
                let (Some(&from), Some(&to)) = (columns.get(link.from), columns.get(link.to))
                else {
                    continue;
                };
                if to <= from && from + 1 < self.elements.len() {
                    columns[link.to] = from + 1;
                    changed = true;
                }
            }
            if !changed {
                break;
            }
        }
        columns
    }
}

/// The gist of caps, short enough for a link in a drawing: the media type, and a
/// line of what matters most of video or audio.
pub fn caps_summary(caps: &str) -> Vec<String> {
    let mut parts = caps.split(", ");
    let media = parts.next().unwrap_or_default().to_owned();
    // `name=(type)value`; commas inside lists and ranges leave parts which no
    // name is looked up in.
    let fields: Vec<(&str, &str)> = parts
        .filter_map(|part| {
            let (name, value) = part.split_once('=')?;
            let value = value.split_once(')').map_or(value, |(_, v)| v);
            let value = value.trim_end_matches(';');
            (!value.starts_with(['{', '[', '<'])).then_some((name, value))
        })
        .collect();
    let field = |wanted: &str| fields.iter().find(|(n, _)| *n == wanted).map(|&(_, v)| v);
    let mut details = Vec::new();
    if let (Some(width), Some(height)) = (field("width"), field("height")) {
        details.push(format!("{width}×{height}"));
    }
    details.extend(field("format").map(str::to_owned));
    if let Some(rate) = field("framerate") {
        details.push(format!("{} fps", rate.strip_suffix("/1").unwrap_or(rate)));
    }
    details.extend(field("rate").map(|rate| format!("{rate} Hz")));
    details.extend(field("channels").map(|channels| format!("{channels} ch")));
    let mut lines = vec![media];
    if !details.is_empty() {
        lines.push(details.join(" "));
    }
    lines
}

/// The answer to a [`PipelineQuery`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PipelineData {
    pub query: PipelineQuery,
    pub content: Result<Pipeline, String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pipeline(elements: usize, links: &[(usize, usize)]) -> Pipeline {
        Pipeline {
            elements: vec![Element::default(); elements],
            links: links
                .iter()
                .map(|&(from, to)| Link {
                    from,
                    to,
                    ..Link::default()
                })
                .collect(),
            ..Pipeline::default()
        }
    }

    #[test]
    fn columns_follow_the_longest_chain() {
        // Elements come in any order, and a branch joins a longer one.
        let p = pipeline(4, &[(2, 1), (3, 2), (1, 0), (3, 0)]);
        assert_eq!(p.columns(), [3, 2, 1, 0]);
    }

    #[test]
    fn caps_are_summed_up() {
        let video = "video/x-raw, format=(string)I420, width=(int)320, height=(int)240, \
                     framerate=(fraction)30/1, views={ (int)1, (int)2 }";
        assert_eq!(caps_summary(video), ["video/x-raw", "320×240 I420 30 fps"]);
        let audio = "audio/x-raw, rate=(int)44100, channels=(int)1";
        assert_eq!(caps_summary(audio), ["audio/x-raw", "44100 Hz 1 ch"]);
        assert_eq!(caps_summary("ANY"), ["ANY"]);
    }

    #[test]
    fn cycles_end() {
        let p = pipeline(3, &[(0, 1), (1, 2), (2, 1)]);
        assert!(p.columns().iter().all(|&c| c < 3));
    }
}
