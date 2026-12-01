//! Messages between plexure and the Python worker (`plexure._worker`), sent as one
//! JSON document per line. An event may be followed by bytes (see
//! [`Event::bytes_following`]).

use crate::graph::{GraphBuilder, ParamId};
use crate::image::{ImageContent, ImageInfo, ImageQuery};
use crate::interact::{Frame, InteractQuery};
use crate::logs::LogRecord;
use crate::pipeline::{Pipeline, PipelineControl, PipelineInfo, PipelineQuery, PipelineSummary, Tap, TapQuery};
use crate::select::{PickedRow, RowQuery};
use crate::table::{Column, PageQuery, Rows, TableInfo};
use crate::tree::{ValuePage, ValueQuery};
use crate::value::{Choices, Limits};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;

/// Identifies one execution of a node.
pub type RunId = u64;

/// How the worker obtains one argument of a node function.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Arg {
    /// Converted from text to the type `ty`.
    Value {
        name: String,
        ty: String,
        text: String,
    },
    /// Chosen from the fixed set of values of the input.
    Choice {
        name: String,
        /// Which values, by their position.
        indices: Vec<u32>,
        /// Combine them (flags) instead of passing the single one.
        multiple: bool,
    },
    /// The result of an earlier run.
    Result { name: String, run: RunId },
    /// A data frame of what the database has of a node.
    History { name: String, data: QueryData },
    /// The annotations of a layer.
    Annotations {
        name: String,
        form: AnnotationForm,
        data: QueryData,
    },
    /// A function which sets a parameter of type `ty`.
    Setter {
        name: String,
        parameter: ParamId,
        ty: String,
        /// Set if the parameter has the values of an enum, flag or `Literal`,
        /// which are those of the input.
        choices: Option<Choices>,
    },
    /// A function the run reports its progress with, see [`Event::Progress`].
    Progress { name: String },
    /// A function telling whether the run was asked to stop, see
    /// [`Request::Cancel`].
    Cancel { name: String },
}

/// What a node bound to annotations is given them as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationForm {
    /// A data frame of the columns.
    Frame,
    /// A list of shapes.
    List,
    /// Of a batch: a list of shapes per image.
    Nested,
}

/// The stored results of a node, by column, see [`crate::database::Table::data`].
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueryData {
    pub columns: Vec<Column>,
    /// The values of each column. Floats which are not finite are text.
    pub values: Vec<Vec<Json>>,
}

/// A result of a `persist` node, as the worker and the database have it.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Written {
    /// A primitive one as text.
    Value(String),
    /// A file, by its path relative to the data storage.
    File(String),
    /// The bytes of an NPY file, in base64.
    Npy(String),
    /// Structured data as JSON, whose files are named relative to the data
    /// storage.
    Json(String),
    /// Why the worker could not write it; never sent to it.
    Error(String),
}

/// Where the worker writes the result of a run, if it is not a primitive one.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct StoreTo {
    /// The data storage.
    pub data: String,
    /// The directory in it for the files.
    pub folder: String,
}

/// Sent to the worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    /// Call the function of `node`. Inputs without an argument keep their default.
    Run {
        run: RunId,
        node: usize,
        args: Vec<Arg>,
        /// Draw figures in dark colors.
        dark: bool,
        /// Set to have the result written for the database.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        store: Option<StoreTo>,
    },
    /// Take `value`, from the database, as the result of a run of `node`; answered
    /// with [`Event::Done`].
    Load {
        run: RunId,
        node: usize,
        value: Written,
        /// The data storage, which names of files are relative to.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        data: Option<String>,
    },
    /// Ask these runs to stop; each is still answered, with
    /// [`Event::Cancelled`] if it was told to.
    Cancel { runs: Vec<RunId> },
    /// Drop the stored results of these runs.
    Forget { runs: Vec<RunId> },
    /// Encode the result of a run, to be computed with in a browser; answered with
    /// [`Event::Export`].
    Export { id: u64, run: RunId },
    /// Sent to a worker in a browser: what an exported result of another one
    /// encodes, to be used as the result of `run`.
    Import { run: RunId, data: String },
    /// Fetch rows of the data frame a run returned; answered with [`Event::Page`].
    Page { id: u64, query: PageQuery },
    /// Fetch the `columns` of the row which was selected; answered with
    /// [`Event::Row`].
    Row {
        id: u64,
        query: RowQuery,
        columns: Vec<String>,
    },
    /// Fetch an image a run returned; answered with [`Event::Image`].
    Image { id: u64, query: ImageQuery },
    /// Deal with what was done with an interactive plot and draw it; answered
    /// with [`Event::Frame`].
    Interact { id: u64, query: InteractQuery },
    /// Look at, and do something with, the pipeline a run returned; answered with
    /// [`Event::Pipeline`].
    Pipeline { id: u64, query: PipelineQuery },
    /// List all pipelines, after doing something with one if asked to; answered
    /// with [`Event::Pipelines`].
    Pipelines {
        id: u64,
        #[serde(default)]
        action: Option<PipelineControl>,
    },
    /// Look at a buffer passing a pad of a pipeline; answered with
    /// [`Event::Tap`].
    Tap { id: u64, query: TapQuery },
    /// Fetch part of a structured result; answered with [`Event::Value`].
    Value { id: u64, query: ValueQuery },
}

/// What a successful run returned.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Output {
    /// The result as text.
    pub text: String,
    /// Name of the result's type.
    pub ty: String,
    /// The result is not of the annotated return type (supported types only).
    pub mismatch: bool,
    /// Set if the result is a Polars data frame.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub table: Option<TableInfo>,
    /// Set if the result can be seen as an image.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image: Option<Box<ImageInfo>>,
    /// Why a result that should be an image cannot be shown as one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_error: Option<String>,
    /// The result is structured: it can be seen as a tree (see [`crate::tree`]).
    #[serde(default)]
    pub tree: bool,
    /// Set if the result is a GStreamer pipeline.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline: Option<PipelineInfo>,
    /// Why a result that should be a pipeline is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pipeline_error: Option<String>,
    /// What is wrong with the description which is no pipeline, as far as can be
    /// said: it often names what was meant.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pipeline_findings: Vec<crate::pipeline::Finding>,
    /// Of a node defining a parameter: what that is like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<Box<Limits>>,
    /// Figures were drawn for it, in the colors of the run.
    #[serde(default)]
    pub figures: bool,
    /// Of a `persist` node, the result as its database takes it, if it is of the
    /// annotated type; only the engine is told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Written>,
}

/// Why a run failed.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The exception, e.g. `ValueError: boom`.
    pub message: String,
    /// The complete traceback.
    pub details: String,
}

/// The Python sources a browser imports to compute browser nodes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSources {
    /// The name of the chosen file, in `files`.
    pub script: String,
    /// It and the modules it imported from its directory, by their paths relative
    /// to that directory.
    pub files: BTreeMap<String, String>,
    /// Where the Pyodide files of the plexure wheel are, if it has them and
    /// Pyodide has been fetched.
    #[serde(default)]
    pub pyodide: Option<String>,
    /// Where the fetched files of Pyodide are, unless `pyodide` has them too.
    #[serde(default)]
    pub pyodide_files: Option<String>,
}

/// Received from the worker.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Event {
    /// The file was imported; sent first.
    Loaded {
        /// Still to be checked.
        graph: GraphBuilder,
        /// What browsers need to compute the browser nodes, if there are any.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        browser: Option<Box<BrowserSources>>,
    },
    /// Importing failed; sent first, after which the worker exits.
    LoadError { error: String },
    /// Something was logged, at any time, also while importing.
    Log { record: LogRecord },
    Done { run: RunId, output: Output },
    Failed { run: RunId, failure: Failure },
    /// A run which was told to stop is over; what it returned or raised is
    /// discarded.
    Cancelled { run: RunId },
    /// A run says how far it is: `n` of `total`, if that is known.
    Progress {
        run: RunId,
        n: f64,
        #[serde(default)]
        total: Option<f64>,
    },
    /// The answer to [`Request::Export`]: the encoded result (see
    /// `plexure/_codec.py`), or why it cannot be sent.
    Export {
        id: u64,
        data: Result<String, String>,
    },
    /// The answer to [`Request::Page`].
    Page {
        id: u64,
        rows: Result<Rows, String>,
        #[serde(default)]
        marked: Option<u64>,
    },
    /// The answer to [`Request::Row`].
    Row {
        id: u64,
        row: Result<PickedRow, String>,
    },
    /// The answer to [`Request::Image`].
    Image {
        id: u64,
        content: Result<ImageContent, String>,
    },
    /// The answer to [`Request::Interact`]. Its pixels follow it, `bytes` of
    /// them.
    Frame {
        id: u64,
        content: Result<Frame, String>,
        #[serde(default)]
        bytes: u64,
    },
    /// The answer to [`Request::Pipeline`].
    Pipeline {
        id: u64,
        content: Result<Pipeline, String>,
    },
    /// The answer to [`Request::Pipelines`].
    Pipelines {
        id: u64,
        content: Result<Vec<PipelineSummary>, String>,
    },
    /// The answer to [`Request::Tap`]. The values of its picture follow it,
    /// `bytes` of them.
    Tap {
        id: u64,
        content: Result<Tap, String>,
        #[serde(default)]
        bytes: u64,
    },
    /// The answer to [`Request::Value`].
    Value {
        id: u64,
        page: Result<ValuePage, String>,
    },
}

impl Event {
    /// How many bytes follow its line, before the next one.
    pub fn bytes_following(&self) -> u64 {
        match self {
            Self::Frame { bytes, .. } | Self::Tap { bytes, .. } => *bytes,
            _ => 0,
        }
    }

    /// Takes those bytes.
    pub fn attach(&mut self, data: Vec<u8>) {
        match self {
            Self::Frame { content, .. } => {
                if let Ok(frame) = content
                    && let Err(error) = frame.set_data(data)
                {
                    *content = Err(error);
                }
            }
            Self::Tap { content, .. } => {
                if let Ok(tap) = content
                    && let Err(error) = tap.set_data(data)
                {
                    *content = Err(error);
                }
            }
            _ => {}
        }
    }
}
