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

impl PipelineAction {
    /// Whether it would change anything: not if the pipeline is, or is on its way
    /// to, the state it asks for. Setting a property always can.
    pub fn changes(&self, state: PipelineState, pending: Option<PipelineState>) -> bool {
        let target = pending.unwrap_or(state);
        match self {
            Self::Play => target != PipelineState::Playing,
            Self::Pause => target != PipelineState::Paused,
            Self::Stop => target != PipelineState::Null,
            Self::Set { .. } => true,
        }
    }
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

/// How far the negotiation of a link has come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LinkStatus {
    /// Caps were settled on: [`Link::caps`].
    Negotiated,
    /// Not yet, and what the pads can do has something in common.
    #[default]
    Pending,
    /// What the pads can do has nothing in common.
    Incompatible,
}

/// A field in which what a source pad produces and what a sink pad accepts do not
/// meet.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conflict {
    /// A field of the caps, `media type` or `memory`.
    pub field: String,
    /// Its value on the side of the source pad and of the sink pad, as text.
    pub upstream: String,
    pub downstream: String,
}

impl Conflict {
    /// What may be done about it, as far as the field says.
    pub fn suggestion(&self) -> &'static str {
        match self.field.as_str() {
            "media type" => "something has to decode or encode between them",
            "format" => "convert between them: videoconvert (video) or audioconvert (audio)",
            "width" | "height" | "pixel-aspect-ratio" => "scale between them: videoscale",
            "framerate" => "change the rate between them: videorate",
            "rate" => "resample between them: audioresample",
            "channels" | "channel-mask" => "convert between them: audioconvert",
            "memory" => "move between the kinds of memory: videoconvert gives system memory",
            _ => "change what sets it: a caps filter, or a property of one of the elements",
        }
    }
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
    #[serde(default)]
    pub status: LinkStatus,
    /// Until it is: what the source pad could produce and the sink pad accepts
    /// (`ANY` for everything, `EMPTY` for nothing, which says that what comes
    /// before or after it leaves nothing), and what they have in common.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub downstream: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub common: Option<String>,
    /// Of the structures of the caps which come closest to fitting, the fields
    /// in which they differ. Empty if one of the sides is `EMPTY` already.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub conflicts: Vec<Conflict>,
}

/// When the pads of a pad template exist.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Presence {
    Always,
    /// When the element knows what it is given, such as those of `decodebin`.
    Sometimes,
    /// When asked for, such as those of `tee`.
    Request,
}

/// A pad of the element asked about: what its template promises, what it
/// answers to a caps query now, and what was negotiated.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadInfo {
    pub name: String,
    /// A source pad, else a sink pad.
    pub source: bool,
    /// The name of its template, such as `src_%u`.
    #[serde(default)]
    pub template: Option<String>,
    #[serde(default)]
    pub presence: Option<Presence>,
    #[serde(default)]
    pub template_caps: Option<String>,
    /// The caps it says it can have now: those of the template narrowed by the
    /// properties of the element and by what is linked to it.
    pub answers: String,
    /// What was negotiated, once it is.
    #[serde(default)]
    pub current: Option<String>,
    pub linked: bool,
    /// The pad it is linked to, as `element.pad`.
    #[serde(default)]
    pub peer: Option<String>,
}

impl PadInfo {
    /// The pad answers with less than its template promises.
    pub fn narrowed(&self) -> bool {
        self.template_caps.as_ref().is_some_and(|t| *t != self.answers)
    }
}

/// A pad template of an element's factory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PadTemplate {
    pub name: String,
    pub source: bool,
    pub presence: Presence,
    pub caps: String,
    /// How many pads the element has of it.
    pub pads: u32,
}

impl PadTemplate {
    /// Pads which come later and are not there yet.
    pub fn pending(&self) -> bool {
        self.presence != Presence::Always && self.pads == 0
    }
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

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    /// The end of the stream, which only says that.
    #[default]
    Eos,
    Info,
    Warning,
    Error,
}

impl Severity {
    pub fn name(self) -> &'static str {
        match self {
            Self::Eos => "end of stream",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }
}

/// What the bus of a pipeline said, with where it came from.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Message {
    pub severity: Severity,
    /// The path of the element it came from, see [`Element::path`] (or of the
    /// bin); `None` if it came from the pipeline.
    #[serde(default)]
    pub source: Option<String>,
    /// The pad of the element, if that is what said it.
    #[serde(default)]
    pub pad: Option<String>,
    pub text: String,
    /// What the element adds, such as where in its code it was.
    #[serde(default)]
    pub debug: Option<String>,
    /// Of the `GError`: its domain, its code and the name of that code, such as
    /// `gst-stream-error-quark`, 3 and `format`.
    #[serde(default)]
    pub domain: Option<String>,
    #[serde(default)]
    pub code: Option<i32>,
    #[serde(default)]
    pub kind: Option<String>,
    /// It says that negotiation failed.
    #[serde(default)]
    pub negotiation: bool,
    /// Seconds since the pipeline was first looked at.
    #[serde(default)]
    pub at: f64,
}

impl Message {
    /// What it comes from, as `element.pad`.
    pub fn origin(&self) -> String {
        match (&self.source, &self.pad) {
            (Some(source), Some(pad)) => format!("{source}.{pad}"),
            (Some(source), None) => source.clone(),
            (None, _) => "pipeline".to_owned(),
        }
    }

    /// In a line, with the debug text under it.
    pub fn display(&self) -> String {
        let mut text = match self.severity {
            Severity::Eos => self.severity.name().to_owned(),
            severity => format!("{} from {}: {}", severity.name(), self.origin(), self.text),
        };
        if let Some(kind) = &self.kind {
            text.push_str(&format!(" ({kind})"));
        }
        if let Some(debug) = self.debug.as_deref().filter(|d| !d.is_empty()) {
            text.push('\n');
            text.push_str(debug);
        }
        text
    }
}

/// An element which has not reached the state the pipeline is changing to.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Lagging {
    /// Its path, see [`Element::path`].
    pub element: String,
    pub state: PipelineState,
    /// The state it is on its way to.
    #[serde(default)]
    pub pending: Option<PipelineState>,
    /// What it answered to asking for its state: `async` for a change which is
    /// not done (a sink waiting for its first buffer), `no-preroll` for live
    /// sources, or `failure`.
    pub result: String,
}

/// What a latency query of the pipeline says, in seconds.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Latency {
    /// Live pipelines drop buffers which are late.
    pub live: bool,
    pub min: f64,
    /// `None`: nothing limits it.
    pub max: Option<f64>,
}

/// How long a change of state is waited for before it is called stuck, seconds.
pub const STUCK_AFTER: f64 = 2.0;

/// Something wrong with a pipeline, or the description of one, found without
/// running it.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    pub severity: Severity,
    pub message: String,
    /// What may be done about it, or what was meant.
    #[serde(default)]
    pub hint: Option<String>,
    /// The element it is about, by its path.
    #[serde(default)]
    pub element: Option<String>,
}

impl Finding {
    /// In a line or two.
    pub fn display(&self) -> String {
        let hint = self.hint.as_deref().map(|h| format!("\n  {h}")).unwrap_or_default();
        format!("{}: {}{hint}", self.severity.name(), self.message)
    }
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
    /// What is wrong with how it is put together, such as pads linked to nothing.
    #[serde(default)]
    pub findings: Vec<Finding>,
    /// While the state is changing: the elements which have not arrived at it yet.
    #[serde(default)]
    pub lagging: Vec<Lagging>,
    /// Seconds the change of state has taken so far, if one is under way.
    #[serde(default)]
    pub waiting: Option<f64>,
    /// Asked of the pipeline when it is paused or playing.
    #[serde(default)]
    pub latency: Option<Latency>,
    /// Likewise its pads, and the pad templates of its factory.
    #[serde(default)]
    pub pads: Option<Vec<PadInfo>>,
    #[serde(default)]
    pub templates: Option<Vec<PadTemplate>>,
    /// What its bus said, oldest first: errors, warnings, information and the end
    /// of the stream. Those of an earlier play are gone.
    #[serde(default)]
    pub messages: Vec<Message>,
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
    /// The change of state has taken longer than [`STUCK_AFTER`]: it hangs, rather
    /// than being slow, and waits for [`Self::lagging`].
    pub fn stuck(&self) -> bool {
        self.pending.is_some() && self.waiting.is_some_and(|w| w >= STUCK_AFTER)
    }

    /// The element at `path` is what a stuck change of state waits for.
    pub fn is_waited_for(&self, path: &str) -> bool {
        self.stuck() && self.lagging.iter().any(|l| l.element == path && l.result != "success")
    }

    /// Why an element lags, as far as it can be said.
    pub fn why_lagging(&self, lagging: &Lagging) -> Option<&'static str> {
        let element = self.elements.iter().find(|e| e.path == lagging.element)?;
        match lagging.result.as_str() {
            "async" if element.sources.is_empty() => Some(
                "a sink is ready only once its first buffer arrives: look upstream for what does not produce one",
            ),
            "async" => Some("it is still changing state, which it does on a thread of its own"),
            "failure" => Some("it failed to change state: see its messages"),
            _ => None,
        }
    }

    /// Drops what was asked of one element, which is another now.
    pub fn forget_element(&mut self) {
        self.properties = None;
        self.pads = None;
        self.templates = None;
    }

    /// The worst thing the bus said of the element at `path` (or of what is
    /// inside it, if it is a bin): a warning or an error.
    pub fn worst(&self, path: &str) -> Option<Severity> {
        self.messages
            .iter()
            .filter(|m| m.severity >= Severity::Warning)
            .filter(|m| {
                m.source.as_deref().is_some_and(|s| {
                    s == path || s.strip_prefix(path).is_some_and(|rest| rest.starts_with('/'))
                })
            })
            .map(|m| m.severity)
            .max()
    }

    /// The link where negotiation failed first: of the incompatible ones, the
    /// earliest in the pipeline which has fields in conflict (the others only
    /// have a neighbour which leaves nothing), else the earliest. Failing that, a
    /// link of the element a message says negotiation failed at.
    pub fn first_failure(&self) -> Option<usize> {
        let columns = self.columns();
        let rank = |&(i, l): &(usize, &Link)| (columns.get(l.from).copied(), l.from_pad.clone(), i);
        let unmet = |l: &Link| l.status == LinkStatus::Incompatible;
        let mut found: Vec<_> = self.links.iter().enumerate().filter(|(_, l)| unmet(l)).collect();
        if found.iter().any(|(_, l)| !l.conflicts.is_empty()) {
            found.retain(|(_, l)| !l.conflicts.is_empty());
        }
        if let Some(first) = found.iter().min_by_key(|e| rank(e)) {
            return Some(first.0);
        }
        let said = self.messages.iter().find(|m| m.negotiation)?;
        let source = said.source.as_deref()?;
        let at = self.elements.iter().position(|e| e.path == source)?;
        let open: Vec<_> = self
            .links
            .iter()
            .enumerate()
            .filter(|(_, l)| l.status != LinkStatus::Negotiated && (l.from == at || l.to == at))
            .collect();
        // What it pushes to, if it does, else what pushes to it.
        let first = open.iter().find(|(_, l)| l.from == at).or(open.first())?;
        Some(first.0)
    }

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

/// The structures of caps, each by itself: `ANY` and `EMPTY` stay as they are.
pub fn caps_lines(caps: &str) -> Vec<&str> {
    caps.split("; ").map(str::trim).filter(|s| !s.is_empty()).collect()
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

/// Something to do with the pipeline a run returned, from the list of all.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipelineControl {
    pub run: RunId,
    pub action: PipelineAction,
}

/// How a pipeline is, as the list of all of them says; of the worker.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineSummary {
    pub run: RunId,
    /// The node which returned it, by its number in the graph (not `node`: that
    /// is the name in [`RunningPipeline`], which this is flattened into).
    pub node_index: usize,
    pub state: PipelineState,
    #[serde(default)]
    pub pending: Option<PipelineState>,
    pub elements: u32,
    /// How many errors and warnings its bus said.
    pub errors: u32,
    pub warnings: u32,
    /// Why what it was asked to do was refused.
    #[serde(default)]
    pub refused: Option<String>,
}

/// A pipeline of one of the files a session keeps, shown or not.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunningPipeline {
    /// The name of the file, as the sessions are named.
    pub file: String,
    /// The file is the one shown, so that its tabs can be opened.
    pub shown: bool,
    pub node: String,
    #[serde(flatten)]
    pub summary: PipelineSummary,
}

/// Asks for the pipelines of all files, after doing something with one.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PipelineListQuery {
    /// The file whose pipeline it is for, with what to do with it.
    #[serde(default)]
    pub control: Option<(String, PipelineControl)>,
}

/// The answer to a [`PipelineListQuery`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PipelineList {
    pub query: PipelineListQuery,
    pub content: Result<Vec<RunningPipeline>, String>,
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
    fn messages_tell_where_they_come_from() {
        let message = Message {
            severity: Severity::Error,
            source: Some("bin/sink".into()),
            pad: Some("sink".into()),
            text: "not negotiated".into(),
            debug: Some("gstbasesink.c(1): reason".into()),
            kind: Some("format".into()),
            ..Message::default()
        };
        assert_eq!(
            message.display(),
            "error from bin/sink.sink: not negotiated (format)\ngstbasesink.c(1): reason"
        );
        let end = Message::default();
        assert_eq!(end.display(), "end of stream");
        assert_eq!(Message { severity: Severity::Warning, ..end }.origin(), "pipeline");
        assert!(Severity::Error > Severity::Warning && Severity::Warning > Severity::Info);
    }

    #[test]
    fn the_worst_message_of_an_element() {
        let say = |severity, source: &str| Message {
            severity,
            source: Some(source.into()),
            ..Message::default()
        };
        let p = Pipeline {
            messages: vec![
                say(Severity::Info, "a"),
                say(Severity::Warning, "b"),
                say(Severity::Error, "b"),
                say(Severity::Warning, "bin/c"),
            ],
            ..Pipeline::default()
        };
        assert_eq!(p.worst("a"), None);
        assert_eq!(p.worst("b"), Some(Severity::Error));
        assert_eq!(p.worst("bin"), Some(Severity::Warning));
        assert_eq!(p.worst("bi"), None);
    }

    #[test]
    fn the_first_failure_is_where_fields_conflict() {
        let link = |from, to, status, conflicts: Vec<Conflict>| Link {
            from,
            to,
            status,
            conflicts,
            ..Link::default()
        };
        let conflict = vec![Conflict { field: "format".into(), ..Conflict::default() }];
        // A chain of four, where only the middle link has fields which disagree and
        // the neighbours are left with nothing.
        let mut p = pipeline(4, &[]);
        p.links = vec![
            link(0, 1, LinkStatus::Incompatible, vec![]),
            link(1, 2, LinkStatus::Incompatible, conflict),
            link(2, 3, LinkStatus::Incompatible, vec![]),
        ];
        assert_eq!(p.first_failure(), Some(1));
        // Without conflicts said, the earliest.
        p.links[1].conflicts.clear();
        assert_eq!(p.first_failure(), Some(0));
        // Nothing incompatible: the message says where.
        for l in &mut p.links {
            l.status = LinkStatus::Pending;
        }
        assert_eq!(p.first_failure(), None);
        p.messages.push(Message {
            severity: Severity::Error,
            source: Some("elem".into()),
            negotiation: true,
            ..Message::default()
        });
        assert_eq!(p.first_failure(), None);
        p.elements[2].path = "elem".into();
        assert_eq!(p.first_failure(), Some(2));
        p.links[2].status = LinkStatus::Negotiated;
        assert_eq!(p.first_failure(), Some(1));
    }

    #[test]
    fn caps_come_in_lines() {
        assert_eq!(caps_lines("a/b, x=(int)1; c/d, y={ 1, 2 }"), ["a/b, x=(int)1", "c/d, y={ 1, 2 }"]);
        assert_eq!(caps_lines("EMPTY"), ["EMPTY"]);
    }

    #[test]
    fn pads_answer_with_less_than_their_template() {
        let pad = |template: &str, answers: &str| PadInfo {
            template_caps: Some(template.into()),
            answers: answers.into(),
            ..PadInfo::default()
        };
        assert!(!pad("ANY", "ANY").narrowed());
        assert!(pad("ANY", "video/x-raw").narrowed());
        assert!(!PadInfo::default().narrowed());
        let template = |presence, pads| PadTemplate {
            name: "src_%u".into(),
            source: true,
            presence,
            caps: "ANY".into(),
            pads,
        };
        assert!(template(Presence::Sometimes, 0).pending());
        assert!(!template(Presence::Request, 2).pending());
        assert!(!template(Presence::Always, 0).pending());
    }

    #[test]
    fn a_change_of_state_which_hangs_is_stuck() {
        let element = |path: &str, sources: &[&str]| Element {
            path: path.into(),
            sources: sources.iter().map(|&s| s.to_owned()).collect(),
            ..Element::default()
        };
        let lagging = |path: &str, result: &str| Lagging {
            element: path.into(),
            state: PipelineState::Ready,
            pending: Some(PipelineState::Paused),
            result: result.into(),
        };
        let mut p = Pipeline {
            pending: Some(PipelineState::Paused),
            waiting: Some(0.5),
            elements: vec![element("source", &["src"]), element("sink", &[])],
            ..Pipeline::default()
        };
        assert!(!p.stuck());
        p.waiting = Some(STUCK_AFTER);
        assert!(p.stuck());
        p.pending = None;
        assert!(!p.stuck());
        assert!(p.why_lagging(&lagging("sink", "async")).unwrap().contains("first buffer"));
        assert!(p.why_lagging(&lagging("source", "async")).unwrap().contains("thread"));
        assert!(p.why_lagging(&lagging("source", "failure")).unwrap().contains("failed"));
        assert_eq!(p.why_lagging(&lagging("source", "success")), None);
        assert_eq!(p.why_lagging(&lagging("other", "async")), None);
    }

    #[test]
    fn findings_come_with_what_to_do() {
        let finding = Finding {
            severity: Severity::Error,
            message: "there is no element 'vidoeconvert'".into(),
            hint: Some("did you mean videoconvert?".into()),
            element: None,
        };
        assert_eq!(
            finding.display(),
            "error: there is no element 'vidoeconvert'\n  did you mean videoconvert?"
        );
        let plain = Finding { hint: None, ..finding };
        assert!(!plain.display().contains('\n'));
    }

    #[test]
    fn conflicts_come_with_something_to_try() {
        let conflict = |field: &str| Conflict { field: field.into(), ..Conflict::default() };
        assert!(conflict("format").suggestion().contains("videoconvert"));
        assert!(conflict("width").suggestion().contains("videoscale"));
        assert!(conflict("rate").suggestion().contains("audioresample"));
        assert!(conflict("something-else").suggestion().contains("caps filter"));
    }

    #[test]
    fn actions_which_change_nothing_are_told() {
        use PipelineState::{Null, Paused, Playing, Ready};
        assert!(PipelineAction::Play.changes(Null, None));
        assert!(PipelineAction::Play.changes(Paused, None));
        assert!(!PipelineAction::Play.changes(Playing, None));
        // On its way there already.
        assert!(!PipelineAction::Play.changes(Paused, Some(Playing)));
        assert!(PipelineAction::Pause.changes(Playing, None));
        assert!(!PipelineAction::Pause.changes(Paused, None));
        assert!(!PipelineAction::Pause.changes(Ready, Some(Paused)));
        assert!(PipelineAction::Stop.changes(Playing, None));
        assert!(!PipelineAction::Stop.changes(Null, None));
        assert!(PipelineAction::Stop.changes(Null, Some(Playing)));
    }

    #[test]
    fn the_list_of_all_pipelines_is_json() {
        // The node is named in the row and numbered in its summary: both are
        // fields of the same JSON object.
        let list = PipelineList {
            query: PipelineListQuery::default(),
            content: Ok(vec![RunningPipeline {
                file: "a.py".into(),
                shown: true,
                node: "video".into(),
                summary: PipelineSummary {
                    run: 3,
                    node_index: 1,
                    state: PipelineState::Playing,
                    pending: None,
                    elements: 4,
                    errors: 0,
                    warnings: 1,
                    refused: None,
                },
            }]),
        };
        let json = serde_json::to_string(&list).unwrap();
        assert_eq!(serde_json::from_str::<PipelineList>(&json).unwrap(), list);
    }

    #[test]
    fn cycles_end() {
        let p = pipeline(3, &[(0, 1), (1, 2), (2, 1)]);
        assert!(p.columns().iter().all(|&c| c < 3));
    }
}
