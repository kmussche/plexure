//! Messages between Plexure and the Python worker (`plexure._worker`), sent as one
//! JSON document per line. An event may be followed by bytes (see
//! [`Event::bytes_following`]).

use crate::graph::{GraphBuilder, ParamId};
use crate::image::{ImageContent, ImageInfo, ImageQuery};
use crate::interact::{Frame, InteractQuery};
use crate::logs::LogRecord;
use crate::select::{PickedRow, RowQuery};
use crate::table::{Column, PageQuery, Rows, TableInfo};
use crate::tree::{ValuePage, ValueQuery};
use crate::value::{Choices, Limits};
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::path::PathBuf;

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
    /// A value Python keeps for the branch of a conditional binding at `index`.
    Constant { name: String, index: u32 },
    /// Nothing: `None`, or the Python default of the input.
    Absent { name: String },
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
    /// Both in one object, `plexure.Run`.
    Run { name: String },
    /// The values of the parameters the node depends on, a read-only mapping by
    /// label (`plexure.Parameters`).
    Parameters {
        name: String,
        values: Vec<ParamArg>,
    },
}

/// One value of [`Arg::Parameters`].
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ParamArg {
    /// Converted from text to the type `ty`.
    Value {
        label: String,
        ty: String,
        text: String,
    },
    /// Chosen from the values of input `input` of node `node` (by position in the
    /// graph), which are those of the parameter.
    Choice {
        label: String,
        node: usize,
        input: String,
        indices: Vec<u32>,
        multiple: bool,
    },
}

/// What a node bound to annotations is given them as.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationForm {
    /// A data frame of the columns.
    Frame,
    /// A list of records.
    List,
    /// The record, or `None` if there is none (a table with one per key).
    One,
    /// Of a batch: a list of records per image.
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
    /// The first request of a spare worker (`--spare`): the installed modules
    /// to import ahead, and the sources of the project with what they import,
    /// as the last load said.
    Prepare {
        modules: Vec<String>,
        sources: Vec<PathBuf>,
        imports: Vec<String>,
    },
    /// Tells a spare worker to import the file, as another worker does at once.
    Begin,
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
        /// Set to have what the function shows with `plexure.display` kept as the
        /// value which this id names, and reported with [`Event::Debug`].
        #[serde(default, skip_serializing_if = "Option::is_none")]
        debug: Option<RunId>,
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
    /// From now on, queries for `run` are about `of`: what a run displayed, as it
    /// was when the UI was told of it. Forgetting `run` ends that.
    Alias { run: RunId, of: RunId },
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
    /// The result of `run` of `node`, which the worker before this one had,
    /// encoded as by [`Request::Export`]: it is there as if this one had
    /// computed it. Only said if that fails ([`Event::NotAdopted`]).
    Adopt {
        run: RunId,
        node: usize,
        data: String,
    },
    /// Fetch rows of the data frame a run returned; answered with [`Event::Page`].
    Page { id: u64, query: PageQuery },
    /// Fetch the `columns` of the row which was selected; answered with
    /// [`Event::Row`].
    Row {
        id: u64,
        query: RowQuery,
        columns: Vec<String>,
    },
    /// Say what `str()` is of the records of table `table` (its place in the
    /// graph), as the model makes them; answered with [`Event::Described`].
    Describe {
        id: u64,
        table: usize,
        items: Vec<crate::annotations::Describe>,
    },
    /// Fetch an image a run returned; answered with [`Event::Image`].
    Image { id: u64, query: ImageQuery },
    /// Deal with what was done with an interactive plot and draw it; answered
    /// with [`Event::Frame`].
    Interact { id: u64, query: InteractQuery },
    /// Ask a plugin of the worker (see [`crate::plugin`]); answered with
    /// [`Event::Plugin`].
    Plugin {
        id: u64,
        plugin: String,
        /// What it is asked to do (`op` names the kind of request itself).
        what: String,
        payload: Json,
    },
    /// Fetch part of a structured result; answered with [`Event::Value`].
    Value { id: u64, query: ValueQuery },
    /// Say which runs you have, see [`Event::Underway`]: how the engine finds
    /// a run which was sent to a worker and which that has no trace of.
    Underway { id: u64 },
    /// Say where each of your threads is, for a report of diagnostics, see
    /// [`Event::Diagnosed`]. Answered by the thread which reads requests.
    Diagnose { id: u64 },
}

/// What told files apart when they were looked at, by absolute path (see
/// [`crate::FileStamps`]); `None` where nothing was.
pub type FileStates = BTreeMap<String, Option<String>>;

/// The files something was computed from. It holds while all are as they were.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Files {
    /// A change of these computes it again.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub watched: FileStates,
    /// A change of these only makes it outdated (`track_file(path, watch=False)`).
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub unwatched: FileStates,
}

impl Files {
    pub const fn new() -> Self {
        Self {
            watched: BTreeMap::new(),
            unwatched: BTreeMap::new(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.watched.is_empty() && self.unwatched.is_empty()
    }

    /// The unwatched ones which are not as `now` says they are.
    pub fn changed_unwatched<'a>(&'a self, now: &FileStates) -> Vec<&'a str> {
        let changed = |(path, stamp): &(&String, &Option<String>)| {
            now.get(*path).is_some_and(|now| now != *stamp)
        };
        let files = self.unwatched.iter().filter(changed);
        files.map(|(path, _)| path.as_str()).collect()
    }
}

/// What tells a result apart from others: two of the same digest are the same.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Digest {
    Of(String),
    /// Why there is none: the result counts as one there never was.
    None(String),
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
    /// What plugins say of the result, by their names.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plugin: BTreeMap<String, Json>,
    /// Of a node defining a parameter: what that is like.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parameter: Option<Box<Limits>>,
    /// Figures were drawn for it, in the colors of the run.
    #[serde(default)]
    pub figures: bool,
    /// Of a node which decides what a conditional binding is fed by, the label of
    /// its branch the result chooses (`true`, the text of a number or string, the
    /// name of an enum member...); none if it chooses none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decision: Option<String>,
    /// Of a node tracked by value, what tells the result apart from others.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub digest: Option<Box<Digest>>,
    /// The files it was computed from: those the run read, to which the engine
    /// adds those of the results it took.
    #[serde(default, skip_serializing_if = "Files::is_empty")]
    pub files: Files,
    /// Of a `persist` node, the result as its database takes it, if it is of the
    /// annotated type; only the engine is told.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub value: Option<Written>,
}

/// What a run has displayed so far with `plexure.display`: the values themselves
/// stay in the worker, as a structured value (see [`crate::tree`]) whose children
/// are named by the labels.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Displayed {
    /// How many values are kept.
    pub count: u64,
    /// A short rendering of them, `label=value, ...`.
    pub text: String,
    /// Figures were drawn for them, in the colors of the run.
    #[serde(default)]
    pub figures: bool,
    /// How many values were not kept, as there is a limit.
    #[serde(default)]
    pub dropped: u64,
}

/// Why a run failed.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Failure {
    /// The exception, e.g. `ValueError: boom`.
    pub message: String,
    /// The complete traceback.
    pub details: String,
    /// As [`Output::files`]: it may not fail once one of them changed.
    #[serde(default, skip_serializing_if = "Files::is_empty")]
    pub files: Files,
}

/// The Python sources a browser imports to compute browser nodes.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct BrowserSources {
    /// The name of the chosen file, in `files`.
    pub script: String,
    /// It and the modules it imported from its directory, by their paths relative
    /// to that directory.
    pub files: BTreeMap<String, String>,
    /// Where the Pyodide files of the Plexure wheel are, if it has them and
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
        /// The script and the project's modules it imported, as absolute paths:
        /// the files whose change makes a reload due.
        #[serde(default)]
        sources: Vec<PathBuf>,
        /// The installed modules which were imported, in order, which a spare
        /// worker imports ahead of the next load.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        preload: Vec<String>,
        /// What the import statements of `sources` name.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        imports: Vec<String>,
        /// The jobs the file declares (`plexure.job`).
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        jobs: Vec<crate::job::CodeJob>,
    },
    /// Importing failed; sent first, after which the worker exits.
    LoadError {
        error: String,
    },
    /// Something was logged, at any time, also while importing.
    Log {
        record: LogRecord,
    },
    Done {
        run: RunId,
        output: Output,
    },
    Failed {
        run: RunId,
        failure: Failure,
    },
    /// A run which was told to stop is over; what it returned or raised is
    /// discarded.
    Cancelled {
        run: RunId,
    },
    /// A run, which was asked to keep what it displays, has displayed something
    /// new; sent before it ends, also if that fails.
    Debug {
        run: RunId,
        shown: Displayed,
    },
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
    /// A [`Request::Adopt`] which failed.
    NotAdopted {
        run: RunId,
        error: String,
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
    /// The answer to [`Request::Describe`]: the text of each key, in order.
    Described {
        id: u64,
        texts: Result<Vec<String>, String>,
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
    /// The answer to [`Request::Plugin`]. `bytes` of data follow it.
    Plugin {
        id: u64,
        content: Result<Json, String>,
        #[serde(default)]
        bytes: u64,
        #[serde(skip)]
        data: Vec<u8>,
    },
    /// The answer to [`Request::Value`].
    Value {
        id: u64,
        page: Result<ValuePage, String>,
    },
    /// The answer to [`Request::Underway`]: the runs (of [`Request::Run`] and
    /// [`Request::Load`]) it has received and not yet reported as done, failed
    /// or cancelled, whether they wait or are computed. A run is only left out
    /// after the event which ends it was written, so that what is missing is
    /// either ended already (that event came before this one) or lost.
    Underway { id: u64, runs: Vec<RunId> },
    /// The answer to [`Request::Diagnose`]: the runs it has (as for
    /// `Underway`) and, as text, its threads with their stacks.
    Diagnosed {
        id: u64,
        runs: Vec<RunId>,
        report: String,
    },
}

impl Event {
    /// How many bytes follow its line, before the next one.
    pub fn bytes_following(&self) -> u64 {
        match self {
            Self::Frame { bytes, .. } | Self::Plugin { bytes, .. } => *bytes,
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
            Self::Plugin { data: held, .. } => *held = data,
            _ => {}
        }
    }
}
