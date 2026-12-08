//! Interactive plots. The figure stays in the Python worker: a UI sends what is
//! done with the mouse and keyboard ([`InteractQuery`]) and gets back what the
//! figure then looks like ([`Frame`]), one request at a time. What happens
//! meanwhile is collected, and what can be merged is ([`Events`]). Panning and
//! zooming are previewed by moving the picture there is ([`Events::preview`]).

use crate::engine::{ContextId, ROOT};
use crate::graph::ParamId;
use crate::image::{PlotAspect, PlotLayout};
use crate::protocol::RunId;
use crate::select::CellValue;
use crate::tree::Path;
use serde::{Deserialize, Serialize};

/// How much one step of the scroll wheel zooms (as `SCROLL_ZOOM` in
/// `plexure/_interact.py`).
pub const SCROLL_ZOOM: f32 = 1.2;

/// The left mouse button, as matplotlib numbers them (2 is the middle one, 3 the
/// right one).
pub const LEFT_BUTTON: u8 = 1;

/// Something done with an interactive plot. Positions are in pixels of the frame,
/// from its top left.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PlotEvent {
    Motion {
        x: f32,
        y: f32,
    },
    Press {
        x: f32,
        y: f32,
        button: u8,
        #[serde(default)]
        double: bool,
    },
    Release {
        x: f32,
        y: f32,
        button: u8,
    },
    /// Positive steps are away from the user, which zooms in.
    Scroll {
        x: f32,
        y: f32,
        step: f32,
    },
    /// A key by its matplotlib name, such as `a`, `escape` or `ctrl+z`.
    Key {
        key: String,
        down: bool,
        x: f32,
        y: f32,
    },
    /// The pointer left the plot.
    Leave,
    /// The buttons of matplotlib's navigation toolbar.
    Home,
    Back,
    Forward,
    Pan,
    Zoom,
    /// Time passed: run the timers which are due, such as those of animations.
    Tick,
}

/// Asks for the events to be dealt with, and what the figure then looks like.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct InteractQuery {
    pub run: RunId,
    /// Where in the result the plot is; empty if it is the result.
    #[serde(default)]
    pub path: Path,
    /// Tells the requests of a UI apart.
    pub serial: u64,
    /// The size to draw it at, in pixels.
    pub width: u32,
    pub height: u32,
    /// The resolution, in percent of the figure's own dpi.
    pub dpi_percent: u32,
    /// Send the pixels even if they did not change, as the UI has none.
    #[serde(default)]
    pub full: bool,
    pub events: Vec<PlotEvent>,
    /// What the tab chose to override of the figure's layout and aspect.
    #[serde(default, skip_serializing_if = "PlotLayout::is_default")]
    pub layout: PlotLayout,
    #[serde(default, skip_serializing_if = "PlotAspect::is_default")]
    pub aspect: PlotAspect,
    /// What the UI holds of what a plugin drew (`null` if nothing): the textures
    /// of a Dear ImGui view, for the plugin to say only what changed.
    #[serde(default, skip_serializing_if = "serde_json::Value::is_null")]
    pub held: serde_json::Value,
    /// The context the plot is shown in, whose values what its callbacks set
    /// are: the root unless a tab has values of its own.
    #[serde(default, skip_serializing_if = "is_root")]
    pub context: ContextId,
}

fn is_root(context: &ContextId) -> bool {
    *context == ROOT
}

/// What a session makes the context of an [`InteractQuery`] which names none
/// that the client made: what callbacks set then goes nowhere.
pub const NO_CONTEXT: ContextId = ContextId::MAX;

/// Which of matplotlib's navigation tools is chosen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ToolMode {
    /// The mouse is for the figure's own callbacks and widgets.
    #[default]
    None,
    /// Dragging pans.
    Pan,
    /// Dragging selects what to zoom to.
    Zoom,
}

/// An area of a frame which can be navigated.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct AxesArea {
    /// Left, top, right and bottom, in pixels.
    pub rect: [f32; 4],
    /// Its background, as RGBA.
    pub color: [u8; 4],
}

impl AxesArea {
    pub fn contains(&self, [x, y]: [f32; 2]) -> bool {
        let [left, top, right, bottom] = self.rect;
        x >= left && x <= right && y >= top && y <= bottom
    }
}

/// What a figure looks like after a request.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    /// RGBA, row by row; empty if it looks as before. Sent apart from the rest.
    /// With `drawn`, what that says instead.
    #[serde(skip)]
    pub data: Vec<u8>,
    #[serde(default)]
    pub axes: Vec<AxesArea>,
    #[serde(default)]
    pub mode: ToolMode,
    /// What matplotlib says about what is under the pointer.
    #[serde(default)]
    pub message: String,
    /// The traceback of a callback which failed.
    #[serde(default)]
    pub error: Option<String>,
    /// Milliseconds until a [`PlotEvent::Tick`] is wanted; `None` if no timer
    /// runs.
    #[serde(default)]
    pub timer_ms: Option<u32>,
    /// Whether there is a view in the history to go back to.
    #[serde(default)]
    pub back: bool,
    /// And one to go forward to.
    #[serde(default)]
    pub forward: bool,
    /// The plot lays itself out (plotnine): the layout cannot be chosen.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub own_layout: bool,
    /// What callbacks set while handling the events.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub set: Vec<(ParamId, CellValue)>,
    /// What a plugin draws, instead of a picture, for a view which looks
    /// different than before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Drawn>,
}

/// What a plugin draws in a frame: its own JSON, and how many bytes come with
/// the frame instead of its pixels.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Drawn {
    pub content: serde_json::Value,
    pub bytes: u64,
}

impl Frame {
    /// Takes the pixels sent along, which have to fit.
    pub fn set_data(&mut self, data: Vec<u8>) -> Result<(), String> {
        let expected = u64::from(self.width) * u64::from(self.height) * 4;
        // What a plugin draws has to come, empty only if there is nothing to see.
        let (expected, required) = match &self.drawn {
            Some(drawn) => (drawn.bytes, true),
            None => (expected, false),
        };
        if (!data.is_empty() || required) && data.len() as u64 != expected {
            return Err(format!(
                "a frame of {} × {} pixels came with {} bytes",
                self.width,
                self.height,
                data.len()
            ));
        }
        self.data = data;
        Ok(())
    }
}

/// The answer to an [`InteractQuery`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct FrameData {
    pub run: RunId,
    pub path: Path,
    pub serial: u64,
    pub content: Result<Frame, String>,
}

impl FrameData {
    pub fn new(query: &InteractQuery, content: Result<Frame, String>) -> Self {
        Self {
            run: query.run,
            path: query.path.clone(),
            serial: query.serial,
            content,
        }
    }

    /// How `POST /query` answers an [`InteractQuery`], like [`crate::ImageData::into_bytes`]: the
    /// length of a header, the header and then the pixels.
    pub fn into_bytes(mut self) -> Vec<u8> {
        let data = match &mut self.content {
            Ok(frame) => std::mem::take(&mut frame.data),
            Err(_) => Vec::new(),
        };
        let header = serde_json::to_vec(&self).expect("always serializable");
        let length = u32::try_from(header.len()).expect("a header of less than 4 GiB");
        [&length.to_le_bytes()[..], &header, &data].concat()
    }

    /// The reverse, given the header and the pixels.
    pub fn from_parts(header: &[u8], data: Vec<u8>) -> Result<Self, String> {
        let mut frame: Self = serde_json::from_slice(header).map_err(|e| e.to_string())?;
        if let Ok(content) = &mut frame.content {
            content.set_data(data)?;
        }
        Ok(frame)
    }
}

/// How a part of the picture is moved for a preview: a pixel at `p` is shown at
/// `p * scale + offset`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub scale: f32,
    pub offset: [f32; 2],
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            scale: 1.0,
            offset: [0.0; 2],
        }
    }
}

impl Transform {
    pub fn apply(&self, [x, y]: [f32; 2]) -> [f32; 2] {
        [
            x * self.scale + self.offset[0],
            y * self.scale + self.offset[1],
        ]
    }
}

/// A drag with the left button: where it started and was last.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Drag {
    start: [f32; 2],
    at: [f32; 2],
}

/// The events of one plot on their way to the worker.
#[derive(Debug, Default)]
pub struct Events {
    /// Not sent yet.
    queued: Vec<PlotEvent>,
    /// Sent, and not answered.
    sent: Vec<PlotEvent>,
    /// The drag the picture shown is in the middle of.
    drag: Option<Drag>,
}

/// The drag after `event`, which is the one before moved to where it now is.
fn follow(drag: Option<Drag>, event: &PlotEvent) -> Option<Drag> {
    match *event {
        PlotEvent::Press {
            x,
            y,
            button: LEFT_BUTTON,
            ..
        } => Some(Drag {
            start: [x, y],
            at: [x, y],
        }),
        PlotEvent::Motion { x, y } => drag.map(|d| Drag { at: [x, y], ..d }),
        PlotEvent::Release {
            button: LEFT_BUTTON,
            ..
        } => None,
        _ => drag,
    }
}

impl Events {
    /// Adds an event, merging it with the last one if that says the same.
    pub fn push(&mut self, event: PlotEvent) {
        if event == PlotEvent::Tick && self.queued.contains(&PlotEvent::Tick) {
            return;
        }
        match (self.queued.last_mut(), &event) {
            // Only where it ended up matters.
            (Some(last @ PlotEvent::Motion { .. }), PlotEvent::Motion { .. }) => *last = event,
            (
                Some(PlotEvent::Scroll { x, y, step }),
                &PlotEvent::Scroll {
                    x: new_x,
                    y: new_y,
                    step: more,
                },
            ) if (*x - new_x).abs() < 2.0 && (*y - new_y).abs() < 2.0 => *step += more,
            _ => self.queued.push(event),
        }
    }

    /// Whether there is anything to send.
    pub fn is_empty(&self) -> bool {
        self.queued.is_empty()
    }

    /// Whether any sent are not answered yet.
    pub fn unanswered(&self) -> bool {
        !self.sent.is_empty()
    }

    /// What to send now; only once the previous ones were [answered](Self::answered).
    pub fn send(&mut self) -> Vec<PlotEvent> {
        self.sent = std::mem::take(&mut self.queued);
        self.sent.clone()
    }

    /// The picture shown now includes what was sent.
    pub fn answered(&mut self) {
        self.drag = self.sent.drain(..).fold(self.drag, |d, e| follow(d, &e));
    }

    /// How to show the areas of the picture while it does not include what was
    /// done since: by area, for those which would change.
    pub fn preview(&self, axes: &[AxesArea], mode: ToolMode) -> Vec<(usize, Transform)> {
        let mut transforms = vec![Transform::default(); axes.len()];
        let mut drag = self.drag;
        // The buttons of the toolbar change what dragging does.
        let mut mode = mode;
        for event in self.sent.iter().chain(&self.queued) {
            let before = drag;
            drag = follow(drag, event);
            match *event {
                PlotEvent::Pan => {
                    mode = if mode == ToolMode::Pan {
                        ToolMode::None
                    } else {
                        ToolMode::Pan
                    }
                }
                PlotEvent::Zoom => mode = ToolMode::None,
                PlotEvent::Motion { x, y } | PlotEvent::Release { x, y, .. }
                    if mode == ToolMode::Pan =>
                {
                    let Some(before) = before else { continue };
                    if matches!(event, PlotEvent::Release { button, .. } if *button != LEFT_BUTTON)
                    {
                        continue;
                    }
                    for (area, t) in axes.iter().zip(&mut transforms) {
                        if area.contains(before.start) {
                            t.offset[0] += x - before.at[0];
                            t.offset[1] += y - before.at[1];
                        }
                    }
                }
                PlotEvent::Scroll { x, y, step } => {
                    let factor = SCROLL_ZOOM.powf(step);
                    for (area, t) in axes.iter().zip(&mut transforms) {
                        if area.contains([x, y]) {
                            t.scale *= factor;
                            t.offset[0] = t.offset[0] * factor + x * (1.0 - factor);
                            t.offset[1] = t.offset[1] * factor + y * (1.0 - factor);
                        }
                    }
                }
                _ => {}
            }
        }
        transforms
            .into_iter()
            .enumerate()
            .filter(|(_, t)| *t != Transform::default())
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn motion(x: f32, y: f32) -> PlotEvent {
        PlotEvent::Motion { x, y }
    }

    fn press(x: f32, y: f32) -> PlotEvent {
        PlotEvent::Press {
            x,
            y,
            button: LEFT_BUTTON,
            double: false,
        }
    }

    fn release(x: f32, y: f32) -> PlotEvent {
        PlotEvent::Release {
            x,
            y,
            button: LEFT_BUTTON,
        }
    }

    fn scroll(x: f32, y: f32, step: f32) -> PlotEvent {
        PlotEvent::Scroll { x, y, step }
    }

    const AXES: [AxesArea; 2] = [
        AxesArea {
            rect: [0.0, 0.0, 100.0, 100.0],
            color: [255; 4],
        },
        AxesArea {
            rect: [200.0, 0.0, 300.0, 100.0],
            color: [255; 4],
        },
    ];

    fn offset(x: f32, y: f32) -> Transform {
        Transform {
            scale: 1.0,
            offset: [x, y],
        }
    }

    #[test]
    fn merges_what_says_the_same() {
        let mut events = Events::default();
        for event in [
            motion(1.0, 1.0),
            motion(2.0, 2.0),
            press(2.0, 2.0),
            motion(3.0, 3.0),
            motion(4.0, 4.0),
            release(4.0, 4.0),
            scroll(5.0, 5.0, 1.0),
            scroll(5.0, 5.0, 2.0),
            scroll(50.0, 5.0, 1.0),
            PlotEvent::Tick,
            motion(1.0, 1.0),
            PlotEvent::Tick,
        ] {
            events.push(event);
        }
        assert_eq!(
            events.send(),
            [
                motion(2.0, 2.0),
                press(2.0, 2.0),
                motion(4.0, 4.0),
                release(4.0, 4.0),
                scroll(5.0, 5.0, 3.0),
                scroll(50.0, 5.0, 1.0),
                PlotEvent::Tick,
                motion(1.0, 1.0),
            ]
        );
        assert!(events.is_empty());
        assert!(events.unanswered());
    }

    #[test]
    fn previews_panning_until_the_picture_has_it() {
        let mut events = Events::default();
        events.push(press(10.0, 10.0));
        events.push(motion(15.0, 12.0));
        // Not in pan mode: the mouse is for the figure.
        assert!(events.preview(&AXES, ToolMode::None).is_empty());
        assert_eq!(
            events.preview(&AXES, ToolMode::Pan),
            [(0, offset(5.0, 2.0))]
        );
        events.send();
        events.push(motion(20.0, 10.0));
        assert_eq!(
            events.preview(&AXES, ToolMode::Pan),
            [(0, offset(10.0, 0.0))]
        );
        // The picture has the first part now.
        events.answered();
        assert_eq!(
            events.preview(&AXES, ToolMode::Pan),
            [(0, offset(5.0, -2.0))]
        );
        events.push(release(21.0, 10.0));
        assert_eq!(
            events.preview(&AXES, ToolMode::Pan),
            [(0, offset(6.0, -2.0))]
        );
        events.send();
        events.answered();
        assert!(events.preview(&AXES, ToolMode::Pan).is_empty());
        // Hovering afterwards moves nothing.
        events.push(motion(50.0, 50.0));
        assert!(events.preview(&AXES, ToolMode::Pan).is_empty());
    }

    #[test]
    fn previews_zooming_around_the_pointer() {
        let mut events = Events::default();
        events.push(scroll(250.0, 50.0, 1.0));
        events.send();
        events.push(scroll(250.0, 50.0, 1.0));
        let preview = events.preview(&AXES, ToolMode::None);
        let [(1, transform)] = preview[..] else {
            panic!("{preview:?}");
        };
        assert!((transform.scale - SCROLL_ZOOM * SCROLL_ZOOM).abs() < 1e-5);
        // The point under the pointer stays there.
        let [x, y] = transform.apply([250.0, 50.0]);
        assert!((x - 250.0).abs() < 1e-3 && (y - 50.0).abs() < 1e-3);
    }

    #[test]
    fn frames_travel_as_bytes() {
        let query = InteractQuery {
            held: serde_json::Value::Null,
            run: 7,
            path: Path::default(),
            serial: 3,
            width: 2,
            height: 1,
            dpi_percent: 100,
            full: true,
            layout: Default::default(),
            aspect: Default::default(),
            events: vec![PlotEvent::Tick],
            context: ROOT,
        };
        let frame = Frame {
            set: Vec::new(),
            width: 2,
            height: 1,
            data: vec![1, 2, 3, 4, 5, 6, 7, 8],
            mode: ToolMode::Pan,
            timer_ms: Some(50),
            ..Frame::default()
        };
        let data = FrameData::new(&query, Ok(frame));
        let bytes = data.clone().into_bytes();
        let end = 4 + u32::from_le_bytes(bytes[..4].try_into().unwrap()) as usize;
        let back = FrameData::from_parts(&bytes[4..end], bytes[end..].to_vec());
        assert_eq!(back, Ok(data));
        assert!(FrameData::from_parts(&bytes[4..end], vec![0; 3]).is_err());
    }
}
