//! Exports of jobs: images, plots and tables written to files, one for each combination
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
    /// Where, relative to the base directory of the job, with `{node}`,
    /// `{index}` and `{label}` of the parameters of the axes of the job in it,
    /// e.g. `{method}/f{frequency}/{node}.png`. Empty: the
    /// [`default_pattern`], which is not stored, so that it follows the axes.
    pub path: String,
    /// For plots: how to draw them, if not as the figure is. The format
    /// follows the extension of `path`, so only its size counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plot: Option<PlotRender>,
}

/// The file formats of exports, by the extension of the path.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Png,
    Tiff,
    /// Of plots only.
    Svg,
    /// Of tables only, like all below.
    Csv,
    Tsv,
    Parquet,
    /// The Arrow IPC file format, also called Feather.
    Arrow,
    Json,
    Ndjson,
    /// Excel; the worker needs `xlsxwriter` for it.
    Xlsx,
}

impl Format {
    /// The extensions of the paths of images and plots, lower case.
    pub const PICTURES: [&'static str; 4] = ["png", "tif", "tiff", "svg"];
    /// Those of tables.
    pub const TABLES: [&'static str; 8] = [
        "csv", "tsv", "parquet", "arrow", "feather", "json", "ndjson", "xlsx",
    ];

    /// Whether it is a format of tables, not of pictures.
    pub fn is_table(self) -> bool {
        !matches!(self, Self::Png | Self::Tiff | Self::Svg)
    }

    /// The format `extension` means, whatever its case.
    pub fn of_extension(extension: &str) -> Option<Self> {
        match extension.to_ascii_lowercase().as_str() {
            "png" => Some(Self::Png),
            "tif" | "tiff" => Some(Self::Tiff),
            "svg" => Some(Self::Svg),
            "csv" => Some(Self::Csv),
            "tsv" => Some(Self::Tsv),
            "parquet" => Some(Self::Parquet),
            "arrow" | "feather" => Some(Self::Arrow),
            "json" => Some(Self::Json),
            "ndjson" => Some(Self::Ndjson),
            "xlsx" => Some(Self::Xlsx),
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

/// The pattern an export has while its path is empty: the node, the parameters
/// which take more than one value in the job (`varying`, in the order of the
/// axes), the number of the image of a batch, as PNG, or CSV for a `table`. A
/// job of one combination has `{node}.png` (`{node}.csv`).
pub fn default_pattern(table: bool, batch: bool, varying: &[&str]) -> String {
    let mut pattern = format!("{{{NODE}}}");
    for label in varying {
        pattern.push_str(&format!("_{{{label}}}"));
    }
    if batch {
        pattern.push_str(&format!("_{{{INDEX}}}"));
    }
    pattern.push_str(if table { ".csv" } else { ".png" });
    pattern
}

/// A value as part of a file name: what the file system or a path would take
/// for something else is `_`, also a name which would leave a directory.
pub fn sanitize(value: &str) -> String {
    if matches!(value, "." | "..") {
        return "_".into();
    }
    value
        .chars()
        .map(|c| if matches!(c, '/' | '\\' | ':') || c.is_control() { '_' } else { c })
        .collect()
}

/// Whether `pattern` could name a file outside its base directory: it has a
/// root or drive, or a `..`.
fn leaves_base(pattern: &str) -> bool {
    let mut chars = pattern.chars();
    let (first, second) = (chars.next(), chars.next());
    if matches!(first, Some('/' | '\\'))
        || (first.is_some_and(|c| c.is_ascii_alphabetic()) && second == Some(':'))
    {
        return true;
    }
    pattern.split(['/', '\\']).any(|part| part == "..")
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

/// The parameters which take more than one value in a job, with how many.
pub type Varying<'a> = [(&'a str, usize)];

/// What a template needs to be right for `node` and what the job has.
/// `labels` are those of the parameters its axes give values, `varying`
/// those of them with more than one value. The format of the file, what the
/// path says (the default pattern if it is empty), or why it is no good.
pub fn check(
    export: &Export,
    node: Option<&Node>,
    labels: &BTreeSet<&str>,
    varying: &Varying,
) -> Result<(Format, Vec<Part>, String), String> {
    let name = &export.node;
    let batch = node.is_some_and(|n| n.image.as_ref().is_some_and(|i| i.batch.is_some()));
    let table = node.is_some_and(|n| n.view == Some(ViewKind::Table));
    let pattern = if export.path.trim().is_empty() {
        let names: Vec<&str> = varying.iter().map(|(label, _)| *label).collect();
        default_pattern(table, batch, &names)
    } else {
        export.path.clone()
    };
    let parts = parse_template(&pattern)?;
    // What the node gives says which extensions there are to name.
    let extensions = match node {
        Some(_) if table => extensions(&Format::TABLES),
        Some(_) => extensions(&Format::PICTURES),
        None => extensions(&[&Format::PICTURES[..], &Format::TABLES[..]].concat()),
    };
    let ends = || format!("the path of the export of `{name}` has to end in {extensions}");
    let Some(Part::Text(last)) = parts.last() else {
        return Err(ends());
    };
    let Some(format) = Format::of_path(last) else {
        return Err(ends());
    };
    if pattern.contains('\0') {
        return Err(format!("the path of the export of `{name}` has a NUL"));
    }
    let text: String = parts
        .iter()
        .map(|part| match part {
            Part::Text(text) => text.as_str(),
            _ => "x",
        })
        .collect();
    if leaves_base(&text) {
        return Err(format!(
            "the path of the export of `{name}` has to stay inside the base directory: \
             no root, no drive and no `..`"
        ));
    }
    if let Some(node) = node {
        let plot = match node.view {
            Some(ViewKind::Image | ViewKind::Table) => false,
            Some(ViewKind::Plot) => true,
            _ => return Err(format!("`{name}` returns no image, plot or table")),
        };
        if table && !format.is_table() {
            return Err(format!(
                "`{name}` returns a table, which is written as {}",
                self::extensions(&Format::TABLES)
            ));
        }
        if !table && format.is_table() {
            return Err(format!(
                "`{name}` returns no table: use {}",
                self::extensions(&Format::PICTURES)
            ));
        }
        if format == Format::Svg && !plot {
            return Err(format!(
                "`{name}` returns an image, which cannot be written as SVG: use .png or .tif"
            ));
        }
        if export.plot.is_some() && !plot {
            return Err(format!("`{name}` returns no plot: it has no plot size"));
        }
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
    // Each combination its own file.
    let missing: Vec<String> = varying
        .iter()
        .filter(|(label, _)| !parts.contains(&Part::Label((*label).to_owned())))
        .map(|(label, count)| {
            format!(
                "`{{{label}}}` is missing: the {count} values of {label} would write the \
                 same file"
            )
        })
        .collect();
    if !missing.is_empty() {
        return Err(missing.join("; "));
    }
    Ok((format, parts, pattern))
}

fn extensions(of: &[&str]) -> String {
    of.iter()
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
    /// Of an image or plot; `None` for a table.
    pub info: Option<ImageInfo>,
    /// Where, relative to the base directory of the job; an image of a batch
    /// has its number in it.
    pub path: Rendered,
    /// The base directory of the job (see [`super::Job::base`]).
    pub base: Option<String>,
    pub format: Format,
    /// How to draw a plot, as the session asks the worker for it (see
    /// [`Format::plot_render`]).
    pub plot: Option<PlotRender>,
    /// The job was started by someone who may only write below the root.
    pub confined: bool,
    /// The values of the combination, `label=value, …`.
    pub values: String,
}

/// What came of an [`ExportTask`]: how many files were written, how many
/// were already as they would be (every image of a batch is a file), and how
/// many exist with other bytes and wait to be confirmed (see [`Held`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Written {
    pub written: u64,
    pub unchanged: u64,
    pub pending: u64,
}

/// A file which exists and would change: it is kept, with its bytes, until
/// the user confirms or discards it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Held {
    /// Relative to the base directory, as shown.
    pub path: String,
    /// Where it goes, as the session worked it out.
    pub target: std::path::PathBuf,
    pub bytes: std::sync::Arc<Vec<u8>>,
}

/// A file of a job waiting to be confirmed, for [`super::JobStatus`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PendingFile {
    /// The export's node.
    pub node: String,
    /// Relative to the base directory.
    pub path: String,
    /// The combination, `label=value, …`.
    pub combination: String,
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
    /// Files which exist with other bytes and wait for the user.
    #[serde(default)]
    pub pending: u64,
}

impl ExportStatus {
    /// `pattern` is what the export writes by (the default if its path is empty).
    pub fn new(export: &Export, pattern: &str) -> Self {
        Self {
            node: export.node.clone(),
            path: pattern.to_owned(),
            written: 0,
            unchanged: 0,
            failed: 0,
            pending: 0,
        }
    }
}

/// The whole path of a file of `relative` (a rendered pattern) below the base
/// directory `base` of a job, as the session makes it: `base` is relative to
/// `root`, or absolute, and without one the files go to `root`. Worked out in
/// the text only (`.` and `..` go, nothing is looked up), so that a frontend can
/// show it.
pub fn full_path(root: &str, base: Option<&str>, relative: &str) -> String {
    let base = base.map(str::trim).filter(|b| !b.is_empty());
    let mut parts: Vec<&str> = Vec::new();
    let mut absolute = root.starts_with('/');
    let joined = match base {
        Some(b) if b.starts_with('/') => vec![b, relative],
        Some(b) => vec![root, b, relative],
        None => vec![root, relative],
    };
    for (i, piece) in joined.iter().enumerate() {
        if piece.starts_with('/') && i > 0 {
            parts.clear();
        }
        if piece.starts_with('/') {
            absolute = true;
        }
        for name in piece.split('/') {
            match name {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() && !absolute {
                        parts.push("..");
                    }
                }
                name => parts.push(name),
            }
        }
    }
    let path = parts.join("/");
    if absolute { format!("/{path}") } else { path }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_paths_are_below_the_base_below_the_root() {
        assert_eq!(full_path("/r/p", None, "a/x.png"), "/r/p/a/x.png");
        assert_eq!(full_path("/r/p", Some("out/f"), "x.png"), "/r/p/out/f/x.png");
        assert_eq!(full_path("/r/p", Some("../o"), "x.png"), "/r/o/x.png");
        assert_eq!(full_path("/r/p", Some("/abs/"), "x.png"), "/abs/x.png");
        assert_eq!(full_path("", None, "x.png"), "x.png");
        assert_eq!(full_path("", Some("o"), "./x.png"), "o/x.png");
    }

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
        for path in ["x.jpg", "x", "{node}"] {
            assert!(check(&export(path), None, &none, &[]).is_err(), "{path}");
        }
    }

    #[test]
    fn placeholders_name_the_parameters_of_the_job() {
        let known = labels(&["p"]);
        assert!(check(&export("{node}_{p}_{index}.png"), None, &known, &[]).is_ok());
        let why = check(&export("{q}.png"), None, &known, &[]).unwrap_err();
        assert!(why.contains("`{q}`") && why.contains("`{p}`"), "{why}");
    }

    #[test]
    fn the_default_pattern_names_what_varies() {
        assert_eq!(default_pattern(false, false, &[]), "{node}.png");
        assert_eq!(default_pattern(false, false, &["a", "b"]), "{node}_{a}_{b}.png");
        assert_eq!(default_pattern(false, true, &["a"]), "{node}_{a}_{index}.png");
        assert_eq!(default_pattern(false, true, &[]), "{node}_{index}.png");
        // An empty path means it, and it is right for the axes.
        let known = labels(&["a", "b"]);
        let varying = [("a", 3), ("b", 2)];
        let (format, _, pattern) = check(&export(""), None, &known, &varying).unwrap();
        assert_eq!((format, pattern.as_str()), (Format::Png, "{node}_{a}_{b}.png"));
        let (_, _, pattern) = check(&export("  "), None, &known, &[]).unwrap();
        assert_eq!(pattern, "{node}.png");
    }

    #[test]
    fn every_varying_parameter_has_to_be_in_the_path() {
        let known = labels(&["f", "m", "one"]);
        let varying = [("f", 5), ("m", 2)];
        let why = check(&export("{node}_{m}.png"), None, &known, &varying).unwrap_err();
        assert!(why.contains("`{f}` is missing") && why.contains("5 values of f"), "{why}");
        // In a directory it counts, and a parameter of one value needs none.
        let path = "{m}/f{f}/spectrum.png";
        assert!(check(&export(path), None, &known, &varying).is_ok());
        let (_, parts, _) = check(&export(path), None, &known, &varying).unwrap();
        assert!(parts.contains(&Part::Label("f".into())));
        assert!(check(&export("{node}.png"), None, &known, &[]).is_ok());
    }

    #[test]
    fn paths_stay_below_the_base() {
        let known = labels(&["p"]);
        for bad in [
            "../x.png",
            "a/../../x.png",
            "/x.png",
            "\\x.png",
            "C:/x.png",
            "a/{p}/../x.png",
            "a\\..\\x.png",
        ] {
            let why = check(&export(bad), None, &known, &[]).unwrap_err();
            assert!(why.contains("base directory"), "{bad}: {why}");
        }
        assert!(check(&export("a/b..c/{p}.png"), None, &known, &[]).is_ok());
        // A value which is `..` cannot make a directory of it.
        assert_eq!(sanitize(".."), "_");
        assert_eq!(sanitize("."), "_");
    }
}
