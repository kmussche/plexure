//! What `plexure show` prints of a pipeline, and how it looks at one.

use crate::model::{Link, LinkStatus, Pipeline, PipelineState, caps_lines, caps_summary};
use std::fmt::Write;

/// The first `limit` characters of `text`, saying how many there are if that
/// is not all.
fn shortened(text: &str, limit: usize) -> String {
    match text.char_indices().nth(limit) {
        Some((end, _)) => format!("{}… ({} characters)", &text[..end], text.chars().count()),
        None => text.to_owned(),
    }
}

/// Caps as lines under `indent`, shortened unless `full`: those of video go on
/// for pages.
fn caps_block(caps: &str, indent: &str, full: bool) -> String {
    let limit = if full { usize::MAX } else { 240 };
    let mut text = String::new();
    for line in caps_lines(caps) {
        let _ = writeln!(text, "{indent}{}", shortened(line, limit));
    }
    text
}

fn link_name(pipeline: &Pipeline, link: &Link) -> String {
    let path = |i: usize| pipeline.elements.get(i).map_or("?", |e| e.path.as_str());
    format!(
        "{}.{} -> {}.{}",
        path(link.from),
        link.from_pad,
        path(link.to),
        link.to_pad
    )
}

/// A pipeline as text, for what `plexure show` prints: its state, what is wrong
/// with it (above all where negotiation fails, with the caps of both sides and
/// what may help), its links with what was negotiated, and what its bus said.
pub fn render_pipeline(pipeline: &Pipeline, full: bool) -> String {
    let state = |s: PipelineState| format!("{s:?}").to_lowercase();
    let mut text = format!(
        "pipeline of {} elements, {}",
        pipeline.elements.len(),
        state(pipeline.state)
    );
    if let Some(pending) = pipeline.pending {
        let _ = write!(text, " (changing to {}", state(pending));
        if let Some(waiting) = pipeline.waiting {
            let _ = write!(text, " for {waiting:.0} s");
        }
        text.push(')');
    }
    if let Some(latency) = pipeline.latency {
        let max = latency
            .max
            .map_or("unlimited".to_owned(), |m| format!("{:.0} ms", m * 1000.0));
        let live = if latency.live { "live, " } else { "" };
        let _ = write!(
            text,
            ", {live}latency {:.0} ms to {max}",
            latency.min * 1000.0
        );
    }
    text.push('\n');
    for finding in &pipeline.findings {
        let _ = writeln!(text, "{}", finding.display());
    }
    if pipeline.stuck() {
        text.push_str("the change of state is stuck, waiting for:\n");
        for lagging in &pipeline.lagging {
            let _ = write!(
                text,
                "  {} ({}, {})",
                lagging.element,
                state(lagging.state),
                lagging.result
            );
            if let Some(why) = pipeline.why_lagging(lagging) {
                let _ = write!(text, ": {why}");
            }
            text.push('\n');
        }
    }
    let failure = pipeline.first_failure();
    if let Some(link) = failure.and_then(|i| pipeline.links.get(i)) {
        let _ = writeln!(text, "negotiation fails at {}", link_name(pipeline, link));
        for (title, caps) in [
            ("the source pad can produce", &link.upstream),
            ("the sink pad accepts", &link.downstream),
        ] {
            if let Some(caps) = caps {
                let _ = writeln!(text, "  {title}:");
                text.push_str(&caps_block(caps, "    ", full));
            }
        }
        if link.conflicts.is_empty() {
            text.push_str("  one side has nothing left: look at the links around it\n");
        }
        for conflict in &link.conflicts {
            let _ = writeln!(
                text,
                "  differ in {}: {} against {}\n    try: {}",
                conflict.field,
                conflict.upstream,
                conflict.downstream,
                conflict.suggestion()
            );
        }
    }
    text.push_str("links:\n");
    for (i, link) in pipeline.links.iter().enumerate() {
        let name = link_name(pipeline, link);
        let line = match (&link.caps, link.status) {
            (Some(caps), _) => format!("negotiated {}", caps_summary(caps).join(" ")),
            (None, LinkStatus::Incompatible) if failure == Some(i) => {
                "NO COMMON CAPS (first failure)".into()
            }
            (None, LinkStatus::Incompatible) => "no common caps".into(),
            (None, _) if pipeline.state == PipelineState::Null => {
                "not negotiated, not started".into()
            }
            (None, _) => "not negotiated yet, the pads can work together".into(),
        };
        let _ = writeln!(text, "  {name}: {line}");
    }
    if !pipeline.messages.is_empty() {
        text.push_str("messages:\n");
        for message in &pipeline.messages {
            for (n, line) in message.display().lines().enumerate() {
                let _ = writeln!(text, "{}{line}", if n == 0 { "  " } else { "    " });
            }
        }
    }
    if let Some(pads) = &pipeline.pads {
        text.push_str("pads:\n");
        for pad in pads {
            let kind = if pad.source { "source" } else { "sink" };
            let linked = pad
                .peer
                .as_deref()
                .map_or("not linked".to_owned(), |p| format!("linked to {p}"));
            let _ = writeln!(text, "  {} ({kind}, {linked})", pad.name);
            if let Some(caps) = &pad.current {
                let _ = writeln!(text, "    negotiated:");
                text.push_str(&caps_block(caps, "      ", full));
            }
            let _ = writeln!(
                text,
                "    answers now{}:",
                if pad.narrowed() {
                    " (narrower than its template)"
                } else {
                    ""
                }
            );
            text.push_str(&caps_block(&pad.answers, "      ", full));
            if let Some(template) = pad.template_caps.as_ref().filter(|_| pad.narrowed()) {
                let _ = writeln!(text, "    template:");
                text.push_str(&caps_block(template, "      ", full));
            }
        }
    }
    if let Some(templates) = &pipeline.templates {
        text.push_str("pad templates:\n");
        for template in templates {
            let _ = writeln!(
                text,
                "  {} ({}, {:?}, {} pads{})",
                template.name,
                if template.source { "source" } else { "sink" },
                template.presence,
                template.pads,
                if template.pending() {
                    ", not there yet"
                } else {
                    ""
                }
            );
        }
    }
    if let Some(properties) = &pipeline.properties {
        text.push_str("properties:\n");
        for property in properties {
            let value = property.value.as_deref().unwrap_or("");
            let _ = writeln!(text, "  {} = {}", property.name, shortened(value, 80));
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::Severity;
    #[test]
    fn a_pipeline_is_told_in_words_with_where_it_fails() {
        use crate::model::{Conflict, Element, Message, PadInfo};
        let element = |path: &str| Element {
            path: path.into(),
            sinks: vec!["sink".into()],
            sources: vec!["src".into()],
            ..Element::default()
        };
        let link = |from, to, status, caps: Option<&str>, conflicts| Link {
            from,
            from_pad: "src".into(),
            to,
            to_pad: "sink".into(),
            caps: caps.map(str::to_owned),
            status,
            upstream: (status == LinkStatus::Incompatible)
                .then(|| "video/x-raw, format=(string)I420".into()),
            downstream: (status == LinkStatus::Incompatible)
                .then(|| "video/x-raw, format=(string)RGBA".into()),
            conflicts,
            ..Link::default()
        };
        let pipeline = Pipeline {
            state: PipelineState::Paused,
            elements: vec![element("source"), element("first"), element("second")],
            links: vec![
                link(
                    0,
                    1,
                    LinkStatus::Negotiated,
                    Some("video/x-raw, width=(int)64, height=(int)48"),
                    vec![],
                ),
                link(
                    1,
                    2,
                    LinkStatus::Incompatible,
                    None,
                    vec![Conflict {
                        field: "format".into(),
                        upstream: "(string)I420".into(),
                        downstream: "(string)RGBA".into(),
                    }],
                ),
            ],
            messages: vec![Message {
                severity: Severity::Error,
                source: Some("first".into()),
                text: "not negotiated".into(),
                debug: Some("reason not-negotiated (-4)".into()),
                ..Message::default()
            }],
            pads: Some(vec![PadInfo {
                name: "src".into(),
                source: true,
                answers: "video/x-raw".into(),
                template_caps: Some("ANY".into()),
                linked: true,
                peer: Some("second.sink".into()),
                ..PadInfo::default()
            }]),
            ..Pipeline::default()
        };
        let text = render_pipeline(&pipeline, false);
        assert!(
            text.starts_with("pipeline of 3 elements, paused\n"),
            "{text}"
        );
        assert!(
            text.contains("negotiation fails at first.src -> second.sink"),
            "{text}"
        );
        assert!(
            text.contains("    video/x-raw, format=(string)I420\n"),
            "{text}"
        );
        assert!(
            text.contains("differ in format: (string)I420 against (string)RGBA"),
            "{text}"
        );
        assert!(
            text.contains("try: convert between them: videoconvert"),
            "{text}"
        );
        assert!(
            text.contains("source.src -> first.sink: negotiated video/x-raw 64×48"),
            "{text}"
        );
        assert!(
            text.contains("first.src -> second.sink: NO COMMON CAPS (first failure)"),
            "{text}"
        );
        assert!(
            text.contains("  error from first: not negotiated\n    reason not-negotiated (-4)"),
            "{text}"
        );
        assert!(
            text.contains("answers now (narrower than its template)"),
            "{text}"
        );
    }
}
