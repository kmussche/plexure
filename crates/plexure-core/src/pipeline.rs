//! GStreamer pipelines (a spike). The pipeline a node returns stays in the Python
//! worker (`_pipeline.py`): a UI asks what it is like and tells it what to do with
//! a [`PipelineQuery`], again and again while it is in view. Nothing of the video
//! or audio comes to plexure.

use crate::image::{Dtype, Pixels};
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

/// Asks for a buffer passing a pad of a pipeline a run returned.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapQuery {
    pub run: RunId,
    /// The path of the element, see [`Element::path`].
    pub element: String,
    pub pad: String,
    /// The one answered with last again, rather than a newer one.
    #[serde(default)]
    pub hold: bool,
    /// The largest width and height the picture is wanted at; `None` for that of
    /// the buffer.
    #[serde(default)]
    pub limit: Option<[u32; 2]>,
    /// The [`Tap::serial`] whose values the UI has at this size, or 0.
    #[serde(default)]
    pub have: u64,
}

/// The shape of the picture of a buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapPicture {
    pub width: u32,
    pub height: u32,
    pub channels: u32,
    pub dtype: Dtype,
}

impl TapPicture {
    /// How many bytes its values take; `None` if there are too many to count.
    pub fn byte_len(&self) -> Option<usize> {
        [self.width, self.height, self.channels]
            .iter()
            .try_fold(self.dtype.size(), |n, &d| n.checked_mul(d as usize))
    }
}

/// Some of the metadata of a buffer.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct MetaSection {
    pub title: String,
    /// Names and values.
    pub fields: Vec<(String, String)>,
}

/// A buffer as the UI is told of it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Tap {
    /// Counts the buffers looked at; 0 if there was none.
    pub serial: u64,
    /// A new one passed while the question was waiting.
    #[serde(default)]
    pub flowing: bool,
    #[serde(default)]
    pub picture: Option<TapPicture>,
    /// The width and height of the buffer's picture.
    #[serde(default)]
    pub source: Option<[u32; 2]>,
    /// The video format of the buffer, which the picture may be converted from.
    #[serde(default)]
    pub format: Option<String>,
    #[serde(default)]
    pub caps: Option<String>,
    #[serde(default)]
    pub metadata: Vec<MetaSection>,
    /// Why there is no picture.
    #[serde(default)]
    pub reason: Option<String>,
    /// The values of the picture, as in [`Pixels::data`]; empty if the UI has
    /// them. Sent apart from the rest, as they are.
    #[serde(skip)]
    pub data: Vec<u8>,
}

impl Tap {
    /// Takes the values sent along, which have to fit.
    pub fn set_data(&mut self, data: Vec<u8>) -> Result<(), String> {
        let expected = self.picture.as_ref().and_then(TapPicture::byte_len);
        if !data.is_empty() && expected != Some(data.len()) {
            return Err(format!(
                "a picture came with {} bytes, which does not match its shape",
                data.len()
            ));
        }
        self.data = data;
        Ok(())
    }

    /// The picture, if its values came along; they are moved out.
    pub fn take_pixels(&mut self) -> Option<Pixels> {
        let picture = self.picture?;
        if self.data.is_empty() {
            return None;
        }
        Some(Pixels {
            dtype: picture.dtype,
            width: picture.width,
            height: picture.height,
            channels: picture.channels,
            data: std::mem::take(&mut self.data),
            shapes: Vec::new(),
        })
    }
}

/// The answer to a [`TapQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TapData {
    pub query: TapQuery,
    pub content: Result<Tap, String>,
}

impl TapData {
    /// As `POST /tap` answers, like [`crate::ImageData::into_bytes`]: the length
    /// of a header (4 bytes, little endian), the header and the values.
    pub fn into_bytes(mut self) -> Vec<u8> {
        let data = match &mut self.content {
            Ok(tap) => std::mem::take(&mut tap.data),
            Err(_) => Vec::new(),
        };
        let header = serde_json::to_vec(&self).expect("always serializable");
        let length = u32::try_from(header.len()).expect("a header of less than 4 GiB");
        let mut bytes = Vec::with_capacity(4 + header.len() + data.len());
        bytes.extend_from_slice(&length.to_le_bytes());
        bytes.extend_from_slice(&header);
        bytes.extend_from_slice(&data);
        bytes
    }

    /// Puts [`Self::into_bytes`] together again.
    pub fn from_parts(header: &[u8], data: Vec<u8>) -> Result<Self, String> {
        let mut answer: Self = serde_json::from_slice(header).map_err(|e| e.to_string())?;
        match &mut answer.content {
            Ok(tap) => tap.set_data(data)?,
            Err(_) if data.is_empty() => {}
            Err(_) => return Err("unexpected data".into()),
        }
        Ok(answer)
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
    fn pictures_travel_as_bytes() {
        let data = TapData {
            query: TapQuery {
                run: 3,
                element: "sink".into(),
                pad: "sink".into(),
                hold: false,
                limit: Some([100, 50]),
                have: 0,
            },
            content: Ok(Tap {
                serial: 1,
                picture: Some(TapPicture {
                    width: 2,
                    height: 1,
                    channels: 3,
                    dtype: Dtype::Uint8,
                }),
                data: vec![1, 2, 3, 4, 5, 6],
                ..Tap::default()
            }),
        };
        let bytes = data.clone().into_bytes();
        let header = u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let (header, values) = bytes[4..].split_at(header);
        assert_eq!(TapData::from_parts(header, values.to_vec()).unwrap(), data);
        assert!(TapData::from_parts(header, vec![0; 5]).is_err());
        let mut tap = data.content.unwrap();
        assert_eq!(tap.take_pixels().unwrap().validate(), Ok(()));
        assert_eq!(tap.take_pixels(), None);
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
