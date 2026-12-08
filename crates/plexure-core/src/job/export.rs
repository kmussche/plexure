//! Exports of jobs: images and plots written to files, one for each combination
//! (see [`super`]). This is what is decided without the disk: which paths a
//! template makes, what a path may end in, and how the session is told what to
//! write ([`ExportTask`]) and how it answers ([`ExportReport`]).

use crate::graph::{Node, ViewKind};
use crate::image::{ImageInfo, PlotBackend, PlotRender};
use crate::protocol::RunId;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

/// What a path template may name besides parameters.
pub const NODE: &str = "node";
/// The image of a batch.
pub const INDEX: &str = "index";

/// The result of a node of a job, written to a file for every combination.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Export {
    /// The target whose result is written, by name.
    pub node: String,
    /// Where, relative to the directory of the script, with `{node}`,
    /// `{index}` and `{label}` of the parameters of the axes of the job in it,
    /// e.g. `exports/{node}_f{frequency}.png`.
    pub path: String,
    /// For plots: how to draw them, if not as the figure is. The format
    /// follows the extension of `path`, so only its size counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<PlotRender>,
}

/// The file formats of exports, by the extension of the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Png,
    Tiff,
    /// Of plots only.
    Svg,
}

impl Format {
    /// The extensions of paths, lower case.
    pub const EXTENSIONS: [&'static str; 4] = ["png", "tif", "tiff", "svg"];

    /// The format `extension` means, whatever its case.
    pub fn of_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "tif" | "tiff" => Some(Self::Tiff),
            "svg" => Some(Self::Svg),
            _ => None,
        }
    }

    /// The format of the file `path` names.
    pub fn of_path(path: &str) -> Option<Self> {
        let (_, extension) = path.rsplit_once('.')?;
        Self::of_extension(extension)
    }

    /// How a plot is asked for to be written in this format: SVG by the SVG
    /// backend (at any size), the others as pixels (`None` is the picture
    /// drawn when the node ran).
    pub fn plot_render(self, wanted: Option<PlotRender>) -> Option<PlotRender> {
        let size = wanted.and_then(|w| w.size);
        match (self, size) {
            (Self::Svg, _) => Some(PlotRender {
                backend: PlotBackend::Svg,
                size: None,
            }),
            (_, None) => None,
            (_, size) => Some(PlotRender {
                backend: PlotBackend::Agg,
                size,
            }),
        }
    }
}

/// A piece of a path template.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Part {
    Text(String),
    /// `{node}`.
    Node,
    /// `{index}`.
    Index,
    /// `{label}`: the value of the parameter with that label.
    Label(String),
}

/// Reads a path template: text, with `{name}` for what it names and `{{` and
/// `}}` for braces.
pub fn parse_template(template: &str) -> Result<Vec<Part>, String> {
    let mut parts = Vec::new();
    let mut text = String::new();
    let mut chars = template.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '{' if chars.peek() == Some(&'{') => {
                chars.next();
                text.push('{');
            }
            '}' if chars.peek() == Some(&'}') => {
                chars.next();
                text.push('}');
            }
            '{' => {
                let mut name = String::new();
                loop {
                    match chars.next() {
                        Some('}') => break,
                        Some(c) => name.push(c),
                        None => return Err("a `{` is not closed (`{{` is a brace)".into()),
                    }
                }
                if name.is_empty() {
                    return Err("`{}` names nothing".into());
                }
                if !text.is_empty() {
                    parts.push(Part::Text(std::mem::take(&mut text)));
                }
                parts.push(match name.as_str() {
                    NODE => Part::Node,
                    INDEX => Part::Index,
                    _ => Part::Label(name),
                });
            }
            '}' => return Err("a `}` has no `{` (`}}` is a brace)".into()),
            c => text.push(c),
        }
    }
    if !text.is_empty() {
        parts.push(Part::Text(text));
    }
    Ok(parts)
}

/// A value as part of a file name: what the file system or a path would take
/// for something else is `_`.
pub fn sanitize(value: &str) -> String {
    value
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c })
        .collect()
}

/// A path as a combination makes it: text, except for the image of a batch.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Rendered(pub Vec<Piece>);

/// A piece of a [`Rendered`] path.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Piece {
    Text(String),
    Index,
}

impl Rendered {
    /// Makes a path of `parts`: `node` is the node, `value` the value of a
    /// parameter by its label.
    pub fn new(parts: &[Part], node: &str, value: impl Fn(&str) -> Option<String>) -> Self {
        fn text(pieces: &mut Vec<Piece>, more: &str) {
            match pieces.last_mut() {
                Some(Piece::Text(last)) => last.push_str(more),
                _ => pieces.push(Piece::Text(more.to_owned())),
            }
        }
        let mut pieces = Vec::new();
        for part in parts {
            match part {
                Part::Text(more) => text(&mut pieces, more),
                Part::Node => text(&mut pieces, &sanitize(node)),
                Part::Label(label) => {
                    text(&mut pieces, &sanitize(&value(label).unwrap_or_default()));
                }
                // The image is not known yet.
                Part::Index => pieces.push(Piece::Index),
            }
        }
        Self(pieces)
    }

    /// The path of image `index` of a batch (0 if it is not one).
    pub fn path(&self, index: u64) -> String {
        let mut path = String::new();
        for piece in &self.0 {
            match piece {
                Piece::Text(text) => path.push_str(text),
                Piece::Index => path.push_str(&index.to_string()),
            }
        }
        path
    }

    /// Whether there is an image number in it.
    pub fn has_index(&self) -> bool {
        self.0.contains(&Piece::Index)
    }
}

/// What a template needs to be right for `node` and what the job has.
/// `labels` are those of the parameters its axes give values. The format of
/// the file, or why it is no good.
pub fn check(
    export: &Export,
    node: Option<&Node>,
    labels: &BTreeSet<&str>,
) -> Result<(Format, Vec<Part>), String> {
    let name = &export.node;
    let parts = parse_template(&export.path)?;
    if parts.is_empty() || export.path.trim().is_empty() {
        return Err(format!("the path of the export of `{name}` is empty"));
    }
    let Some(Part::Text(last)) = parts.last() else {
        return Err(format!(
            "the path of the export of `{name}` has to end in {}",
            extensions()
        ));
    };
    let Some(format) = Format::of_path(last) else {
        return Err(format!(
            "the path of the export of `{name}` has to end in {}",
            extensions()
        ));
    };
    if export.path.contains('\0') {
        return Err(format!("the path of the export of `{name}` has a NUL"));
    }
    if let Some(node) = node {
        let plot = match node.view {
            Some(ViewKind::Image) => false,
            Some(ViewKind::Plot) => true,
            _ => return Err(format!("`{name}` returns no image or plot")),
        };
        if format == Format::Svg && !plot {
            return Err(format!(
                "`{name}` returns an image, which cannot be written as SVG: use .png or .tif"
            ));
        }
        if export.plot.is_some() && !plot {
            return Err(format!("`{name}` returns an image: it has no plot size"));
        }
        let batch = node.image.as_ref().is_some_and(|i| i.batch.is_some());
        if batch && !parts.contains(&Part::Index) {
            return Err(format!(
                "`{name}` returns a batch of images: the path needs `{{index}}`"
            ));
        }
    }
    for part in &parts {
        if let Part::Label(label) = part
            && !labels.contains(label.as_str())
        {
            let known: Vec<&str> = [NODE, INDEX].into_iter().chain(labels.iter().copied()).collect();
            return Err(format!(
                "`{{{label}}}` in the path of the export of `{name}` names nothing: the job has {}",
                known
                    .iter()
                    .map(|n| format!("`{{{n}}}`"))
                    .collect::<Vec<_>>()
                    .join(", ")
            ));
        }
    }
    Ok((format, parts))
}

fn extensions() -> String {
    Format::EXTENSIONS
        .iter()
        .map(|e| format!(".{e}"))
        .collect::<Vec<_>>()
        .join(", ")
}

/// A file to write, which the session is asked to: the picture of `run`.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportTask {
    /// Tells it apart, for its [`ExportReport`].
    pub id: u64,
    pub job: super::JobId,
    /// What the user calls the job, for messages.
    pub title: String,
    pub node: String,
    /// The result, which the combination's context keeps until the file is
    /// written.
    pub run: RunId,
    pub info: ImageInfo,
    /// Where, relative to the directory of the script; an image of a batch
    /// has its number in it.
    pub path: Rendered,
    pub format: Format,
    /// How to draw a plot, as the session asks the worker for it (see
    /// [`Format::plot_render`]).
    pub plot: Option<PlotRender>,
    /// The job was started by someone who may only write below the root.
    pub confined: bool,
    /// The values of the combination, `label=value, …`.
    pub values: String,
}

/// What came of an [`ExportTask`]: how many files were written, and how many
/// were already as they would be (every image of a batch is a file).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    pub written: u64,
    pub unchanged: u64,
}

/// What an export of a job has done in this pass, for [`super::JobStatus`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExportStatus {
    pub node: String,
    /// The template.
    pub path: String,
    #[serde(default)]
    pub written: u64,
    #[serde(default)]
    pub unchanged: u64,
    #[serde(default)]
    pub failed: u64,
}

impl ExportStatus {
    pub fn new(export: &Export) -> Self {
        Self {
            node: export.node.clone(),
            path: export.path.clone(),
            written: 0,
            unchanged: 0,
            failed: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels<'a>(names: &[&'a str]) -> BTreeSet<&'a str> {
        names.iter().copied().collect()
    }

    fn export(path: &str) -> Export {
        Export {
            node: "plot".into(),
            path: path.into(),
            plot: None,
        }
    }

    #[test]
    fn templates_have_text_and_names_and_braces() {
        assert_eq!(
            parse_template("a/{node}_{f}{{x}}.png").unwrap(),
            [
                Part::Text("a/".into()),
                Part::Node,
                Part::Text("_".into()),
                Part::Label("f".into()),
                Part::Text("{x}.png".into()),
            ]
        );
        for bad in ["{", "a{b", "}", "{}"] {
            assert!(parse_template(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn values_are_made_safe_for_file_names() {
        assert_eq!(sanitize("a/b\\c:d\ne"), "a_b_c_d_e");
        assert_eq!(sanitize("0.5 m"), "0.5 m");
    }

    #[test]
    fn rendering_keeps_the_image_number_for_later() {
        let parts = parse_template("{node}/{p}_{index}_{q}.png").unwrap();
        let value = |label: &str| Some(format!("<{label}>"));
        let rendered = Rendered::new(&parts, "a/b", value);
        assert_eq!(
            rendered.0,
            [
                Piece::Text("a_b/<p>_".into()),
                Piece::Index,
                Piece::Text("_<q>.png".into()),
            ]
        );
        assert_eq!(rendered.path(7), "a_b/<p>_7_<q>.png");
        assert!(rendered.has_index());
        let plain = Rendered::new(&parse_template("x{p}.tif").unwrap(), "n", value);
        assert!(!plain.has_index());
        assert_eq!(plain.path(0), "x<p>.tif");
    }

    #[test]
    fn the_extension_chooses_the_format() {
        assert_eq!(Format::of_path("a/b.PNG"), Some(Format::Png));
        assert_eq!(Format::of_path("b.tif"), Some(Format::Tiff));
        assert_eq!(Format::of_path("b.tiff"), Some(Format::Tiff));
        assert_eq!(Format::of_path("b.svg"), Some(Format::Svg));
        assert_eq!(Format::of_path("b.jpg"), None);
        assert_eq!(Format::of_path("b"), None);
        let none = labels(&[]);
        for path in ["x.jpg", "x", "{node}", ""] {
            assert!(check(&export(path), None, &none).is_err(), "{path}");
        }
    }

    #[test]
    fn placeholders_name_the_parameters_of_the_job() {
        let known = labels(&["p"]);
        assert!(check(&export("{node}_{p}_{index}.png"), None, &known).is_ok());
        let why = check(&export("{q}.png"), None, &known).unwrap_err();
        assert!(why.contains("`{q}`") && why.contains("`{p}`"), "{why}");
    }
}
