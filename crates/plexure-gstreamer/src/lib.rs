//! GStreamer pipelines as results of nodes (a plugin of plexure, see
//! `docs/plugins.md`; experimental). The pipeline a node returns stays in the
//! Python worker (`plexure/ext/gstreamer`): a UI asks what it is like and tells
//! it what to do with it, again and again while it is in view. Nothing of the
//! video or audio comes to plexure.
//!
//! This is the half without UI: the types of what is said, and what `plexure
//! show` prints. The views are in [`ui`], behind the feature of that name.

pub mod model;
mod show;
#[cfg(feature = "ui")]
pub mod ui;

use model::{
    GST_PIPELINE, Pipeline, PipelineAction, PipelineInfo, PipelineQuery, PipelineState, Severity,
};
use plexure_core::{Claim, Plugin, ShowHost};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

pub use show::render_pipeline;

/// What the plugin is called, by the graph, the worker and the UI.
pub const NAME: &str = "gstreamer";

/// The plugin, to be registered (see `plexure-ext`).
pub static GSTREAMER: Gstreamer = Gstreamer;

pub struct Gstreamer;

const CLAIMS: &[Claim] = &[Claim {
    annotation: GST_PIPELINE,
    class: "Pipeline",
    module_root: "gi",
    module_suffix: ".Gst",
    plot: false,
}];

/// How long to look at a pipeline which is played to see what happens.
const PLAY_POLL: Duration = Duration::from_millis(200);

impl Plugin for Gstreamer {
    fn name(&self) -> &'static str {
        NAME
    }

    fn claims(&self) -> &'static [Claim] {
        CLAIMS
    }

    fn view_label(&self, entry: &Json) -> Option<&'static str> {
        let info: PipelineInfo = serde_json::from_value(entry.clone()).ok()?;
        info.error.is_none().then_some("pipeline")
    }

    fn notes(&self, entry: &Json) -> Vec<String> {
        let Ok(info) = serde_json::from_value::<PipelineInfo>(entry.clone()) else {
            return Vec::new();
        };
        match info.error {
            Some(error) if info.findings.is_empty() => vec![format!("error: {error}")],
            Some(_) => info.findings.iter().map(model::Finding::display).collect(),
            None => Vec::new(),
        }
    }

    /// The pipeline as it is now; with the option `play`, after playing it until
    /// it is either playing, stuck or has said an error, for at most that many
    /// seconds. It is stopped again, so that looking leaves what it holds free.
    fn content(
        &self,
        host: &dyn ShowHost,
        run: u64,
        entry: &Json,
        options: &BTreeMap<String, String>,
    ) -> Option<Result<Json, String>> {
        // What is no pipeline is shown as text, with what is wrong with it.
        let info: PipelineInfo = serde_json::from_value(entry.clone()).ok()?;
        if info.error.is_some() {
            return None;
        }
        let ask = |action: Option<PipelineAction>| -> Result<Pipeline, String> {
            let query = PipelineQuery {
                run,
                element: options.get("element").cloned(),
                action,
            };
            let payload = serde_json::to_value(query).map_err(|e| e.to_string())?;
            let answer = host.ask("pipeline", payload)?;
            serde_json::from_value(answer).map_err(|e| e.to_string())
        };
        let looked = || -> Result<Pipeline, String> {
            let Some(seconds) = options.get("play") else {
                return ask(None);
            };
            let seconds: f64 = seconds
                .parse()
                .map_err(|_| format!("`play` is a number of seconds, not `{seconds}`"))?;
            let started = Instant::now();
            let mut now = ask(Some(PipelineAction::Play))?;
            if let Some(refused) = &now.refused {
                return Err(refused.clone());
            }
            let done = |p: &Pipeline| {
                let failed = p.messages.iter().any(|m| m.severity == Severity::Error);
                failed || p.stuck() || (p.state == PipelineState::Playing && p.pending.is_none())
            };
            while !done(&now) && started.elapsed().as_secs_f64() < seconds {
                std::thread::sleep(PLAY_POLL);
                now = ask(None)?;
            }
            // Not for good: what asked to look is not who decides whether it plays.
            let _ = ask(Some(PipelineAction::Stop));
            Ok(now)
        };
        Some(looked().and_then(|p| serde_json::to_value(p).map_err(|e| e.to_string())))
    }

    fn render(&self, content: &Json, full: bool) -> Result<String, String> {
        let pipeline: Pipeline =
            serde_json::from_value(content.clone()).map_err(|e| e.to_string())?;
        Ok(render_pipeline(&pipeline, full))
    }
}
