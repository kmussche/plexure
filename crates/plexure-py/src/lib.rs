//! Python bindings (module `plexure._plexure`). Thin wrappers around `plexure-core`.
//!
//! `node`, `bind`, `image`, `plot` and `Parameter` build up the *global* compute graph, which lives
//! in this module and is exposed to Python as a JSON document (`graph_json`).

mod library;

use library::{Declaration, Instance};
use plexure_core::Query as Queried;
use plexure_core::command::resolve_parameter;
use plexure_core::database::check_mode;
use plexure_core::graph::{
    Annotate as AnnotateSpec, Branch as GraphBranch, BranchSource, Conditional as GraphConditional,
    LayerField, Metadata, MetadataId, Override as GraphOverride, ParamKey, Region, ShapeKind,
    Transform as GraphTransform,
};
use plexure_core::job::{
    Axis as JobAxis, CodeJob, Export as JobExportSpec, Job as JobSpec, Values as AxisSpec,
};
use plexure_core::table::{DATAFRAME, is_dataframe};
use plexure_core::{
    Binding, Choices, DEFAULT_RECENT, DefaultValue, FIGURE, GraphBuilder, GraphError, ImageSpec,
    Input, Kind, Limits, Node as GraphNode, NodeId, PATH, PIL_IMAGE, PLEXURE_IMAGE, PLOTNINE,
    PLOTNINE_COMPOSE, ParamId, Parameter as GraphParameter, PathType, PersistMode, PlotSettings,
    PluginName, ResultKind, Selector, Storage, ValueChoice, ValueType, ViewKind,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{
    PyBool, PyBytes, PyDict, PyFloat, PyFrozenSet, PyInt, PyList, PySet, PyString, PyTuple, PyType,
};
use std::cmp::Ordering;
use std::collections::HashSet;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// The global compute graph. `epoch` changes on `clear_graph`, so that objects
/// created before are recognised as stale instead of aliasing new ones.
struct Global {
    graph: GraphBuilder,
    /// The node functions, indexed like the graph's nodes.
    functions: Vec<Py<PyAny>>,
    /// The values of explicit parameters with choices, indexed like the graph's
    /// parameters.
    parameter_values: Vec<Option<Vec<Py<PyAny>>>>,
    /// The same of every input of every node.
    input_values: Vec<Vec<Option<Vec<Py<PyAny>>>>>,
    /// The functions `transform` applies to what inputs are given, of every input
    /// of every node.
    input_transforms: Vec<Vec<Option<Py<PyAny>>>>,
    /// The classes of the tables of metadata, indexed like the graph's tables.
    tables: Vec<LayerClass>,
    /// Of every node whose result can decide a conditional binding, what it returns.
    deciders: Vec<Option<Decider>>,
    /// The jobs `plexure.job` declared, in order.
    jobs: Vec<JobDecl>,
    /// The nodes made of those of libraries.
    instances: Vec<Instance>,
    epoch: u64,
}

/// What a node returns, which can decide what a conditional binding is fed by.
struct Decider {
    /// `bool`, `int`, `str`, or the annotation of what has choices.
    ty: String,
    /// For an enum or `Literal`.
    choice: Option<Choice>,
    /// Whether a conditional binding is decided by it: the worker says what its
    /// results choose.
    used: bool,
}

static GLOBAL: Mutex<Global> = Mutex::new(Global {
    graph: GraphBuilder {
        nodes: Vec::new(),
        parameters: Vec::new(),
        metadata: Vec::new(),
    },
    functions: Vec::new(),
    parameter_values: Vec::new(),
    input_values: Vec::new(),
    input_transforms: Vec::new(),
    tables: Vec::new(),
    deciders: Vec::new(),
    jobs: Vec::new(),
    instances: Vec::new(),
    epoch: 0,
});

fn global() -> MutexGuard<'static, Global> {
    GLOBAL
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

fn graph_error(e: GraphError) -> PyErr {
    PyValueError::new_err(e.to_string())
}

/// Returns the Plexure version.
#[pyfunction]
fn version() -> &'static str {
    plexure_core::version()
}

/// Adds two integers (placeholder to prove the bindings work).
#[pyfunction]
fn add(a: i64, b: i64) -> i64 {
    plexure_core::add(a, b)
}

/// A type with a fixed set of values: what to choose from, and the values.
struct Choice {
    choices: Choices,
    values: Vec<Py<PyAny>>,
}

impl Choice {
    /// Whether what is shown to choose from are strings to the user: the names of
    /// enum members, or the values of a `Literal` which is all of them.
    fn shows_strings(&self, py: Python<'_>) -> PyResult<bool> {
        let enum_class = py.import("enum")?.getattr("Enum")?;
        for value in &self.values {
            let value = value.bind(py);
            if !value.is_instance_of::<PyString>() && !value.is_instance(&enum_class)? {
                return Ok(false);
            }
        }
        Ok(true)
    }

    fn clone_values(&self, py: Python<'_>) -> Vec<Py<PyAny>> {
        self.values.iter().map(|v| v.clone_ref(py)).collect()
    }

    fn clone_ref(&self, py: Python<'_>) -> Self {
        Self {
            choices: self.choices.clone(),
            values: self.clone_values(py),
        }
    }

    /// The choices of an `enum.Enum`, `enum.Flag` or `typing.Literal` annotation.
    fn of(annotation: &Bound<'_, PyAny>) -> PyResult<Option<Self>> {
        let py = annotation.py();
        let typing = py.import("typing")?;
        let origin = typing.call_method1("get_origin", (annotation,))?;
        if origin.is(&typing.getattr("Literal")?) {
            return Self::literal(annotation).map(Some);
        }
        let Ok(class) = annotation.cast::<PyType>() else {
            return Ok(None);
        };
        let enum_module = py.import("enum")?;
        if !class.is_subclass(&enum_module.getattr("Enum")?)? {
            return Ok(None);
        }
        let multiple = class.is_subclass(&enum_module.getattr("Flag")?)?;
        // Without aliases, and for flags without combinations.
        let mut options = Vec::new();
        let mut values = Vec::new();
        for member in class.try_iter()? {
            let member = member?;
            options.push(member.getattr("name")?.extract()?);
            values.push(member.unbind());
        }
        Ok(Some(Self {
            choices: Choices { options, multiple },
            values,
        }))
    }

    fn literal(annotation: &Bound<'_, PyAny>) -> PyResult<Self> {
        let py = annotation.py();
        let args = py
            .import("typing")?
            .call_method1("get_args", (annotation,))?;
        let enum_class = py.import("enum")?.getattr("Enum")?;
        let values: Vec<Bound<'_, PyAny>> = args.try_iter()?.collect::<PyResult<_>>()?;
        let repr = |v: &Bound<'_, PyAny>| -> PyResult<String> { v.repr()?.extract() };
        let mut options = Vec::new();
        for value in &values {
            // As plain as can be: `x` rather than `'x'`.
            options.push(if value.is_instance(&enum_class)? {
                value.getattr("name")?.extract()?
            } else {
                match value.extract::<String>() {
                    Ok(text) if !text.is_empty() => text,
                    _ => repr(value)?,
                }
            });
        }
        // Such as `Literal["1", 1]`.
        if options.iter().collect::<HashSet<_>>().len() != options.len() {
            options = values.iter().map(repr).collect::<PyResult<_>>()?;
        }
        Ok(Self {
            choices: Choices {
                options,
                multiple: false,
            },
            values: values.into_iter().map(Bound::unbind).collect(),
        })
    }

    /// The text standing for a default value; `None` if it is not one of these.
    fn default_text(&self, default: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
        let py = default.py();
        // Told apart by type too: `True` is not the choice `1`.
        let same = |value: &Py<PyAny>| -> PyResult<bool> {
            let value = value.bind(py);
            Ok(value.get_type().is(default.get_type()) && value.eq(default)?)
        };
        if !self.choices.multiple {
            for (i, value) in self.values.iter().enumerate() {
                if same(value)? {
                    return Ok(Some(self.choices.options[i].clone()));
                }
            }
            return Ok(None);
        }
        let Some(first) = self.values.first() else {
            return Ok(None);
        };
        let class = first.bind(py).get_type();
        if !default.get_type().is(&class) {
            return Ok(None);
        }
        let mut indices = Vec::new();
        let mut combined = class.call1((0,))?;
        for (i, value) in (0..).zip(&self.values) {
            let value = value.bind(py);
            if default.call_method1("__and__", (value,))?.eq(value)? {
                combined = combined.call_method1("__or__", (value,))?;
                indices.push(i);
            }
        }
        Ok(combined.eq(default)?.then(|| self.choices.text(&indices)))
    }
}

/// The default value of an input of type `ty`, as it would be typed into the UI.
fn default_text(ty: &str, default: &Bound<'_, PyAny>) -> Option<String> {
    let is_int = default.is_instance_of::<PyInt>() && !default.is_instance_of::<PyBool>();
    match ValueType::from_annotation(ty)? {
        ValueType::Float if is_int => default.str().ok()?.extract().ok(),
        ValueType::Float if default.is_instance_of::<PyFloat>() => {
            default.repr().ok()?.extract().ok()
        }
        ValueType::Int if is_int => default.str().ok()?.extract().ok(),
        ValueType::Bool if default.is_instance_of::<PyBool>() => {
            default.extract::<bool>().ok().map(|b| b.to_string())
        }
        ValueType::Str => default.extract().ok(),
        ValueType::Path => path_text(default),
        _ => None,
    }
}

/// A path as text, given as a `str` or a `pathlib.PurePath`; `None` for anything
/// else, or what cannot be sent.
fn path_text(value: &Bound<'_, PyAny>) -> Option<String> {
    if value.is_instance_of::<PyString>() {
        return value.extract().ok();
    }
    let pure = value
        .py()
        .import("pathlib")
        .ok()?
        .getattr("PurePath")
        .ok()?;
    if !value.is_instance(&pure).ok()? {
        return None;
    }
    value.str().ok()?.extract().ok()
}

/// Whether a class is `plotnine.composition.Compose` or a subclass (`Beside`,
/// `Stack`): by its base classes, not its name.
fn is_plotnine_composition(class: &Bound<'_, PyAny>) -> PyResult<bool> {
    for base in class.getattr("__mro__")?.try_iter()? {
        let base = base?;
        let name: String = base.getattr("__qualname__")?.extract()?;
        let module: String = base.getattr("__module__")?.extract()?;
        if name == "Compose" && module.split('.').next() == Some("plotnine") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Renders a type annotation as text.
fn annotation_text(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_none() {
        return Ok("None".into());
    }
    // By identity: other libraries have classes called `Path` too.
    if obj.is(&obj.py().import("pathlib")?.getattr("Path")?) {
        return Ok(PATH.into());
    }
    if obj.is_instance_of::<PyType>() && !obj.hasattr("__origin__")? {
        let name: String = obj.getattr("__qualname__")?.extract()?;
        // Told apart from other libraries' data frames, images and figures.
        if let Some(claim) = plexure_core::plugin::claims_class(&name) {
            let module: String = obj.getattr("__module__")?.extract()?;
            if let Some((_, claim)) = plexure_core::plugin::claimed_class(&name, &module) {
                return Ok(claim.annotation.into());
            }
            let _ = claim;
        }
        if is_plotnine_composition(obj)? {
            return Ok(PLOTNINE_COMPOSE.into());
        }
        if matches!(
            name.as_str(),
            "DataFrame" | "Table" | "Image" | "Figure" | "ggplot"
        ) {
            let module: String = obj.getattr("__module__")?.extract()?;
            match (name.as_str(), module.split('.').next()) {
                ("DataFrame", Some("polars")) => return Ok(DATAFRAME.into()),
                ("DataFrame", Some("pandas")) => return Ok("pandas.DataFrame".into()),
                ("DataFrame", Some("cudf")) => return Ok("cudf.DataFrame".into()),
                ("DataFrame", Some("modin")) => return Ok("modin.pandas.DataFrame".into()),
                ("Table", Some("pyarrow")) => return Ok("pyarrow.Table".into()),
                ("Image", Some("PIL")) => return Ok(PIL_IMAGE.into()),
                ("Image", Some("plexure")) => return Ok(PLEXURE_IMAGE.into()),
                ("Figure", Some("matplotlib")) => return Ok(FIGURE.into()),
                ("ggplot", Some("plotnine")) => return Ok(PLOTNINE.into()),
                _ => {}
            }
        }
        return Ok(name);
    }
    let mut text: String = obj.str()?.extract()?;
    if text.starts_with("typing.Literal[") {
        text = text.split_off("typing.".len());
    }
    // As in `list[Model]`: the name the worker imports the script as is noise.
    let text = text.replace("__plexure__.", "");
    Ok(text
        .replace("plexure._shapes.", "plexure.")
        .replace("plexure._image.", "plexure."))
}

/// Whether results annotated like this can be seen as a tree: those which are
/// [`is_structured`], and dataclasses, which are shown but not stored. Those of
/// Plexure, such as its shapes, are what they are and not their fields.
fn is_tree(annotation: &Bound<'_, PyAny>) -> PyResult<bool> {
    if is_structured(annotation)? {
        return Ok(true);
    }
    let py = annotation.py();
    let origin = py
        .import("typing")?
        .call_method1("get_origin", (annotation,))?;
    let class = if origin.is_none() {
        annotation
    } else {
        &origin
    };
    let Ok(class) = class.cast::<PyType>() else {
        return Ok(false);
    };
    let dataclass = py
        .import("dataclasses")?
        .call_method1("is_dataclass", (class,))?;
    Ok(dataclass.is_truthy()? && !class.module()?.to_str()?.starts_with("plexure"))
}

/// Whether results annotated like this are structured, so that they can be seen
/// as a tree: dicts, lists and tuples (and their subclasses, such as named
/// tuples), and pydantic models.
fn is_structured(annotation: &Bound<'_, PyAny>) -> PyResult<bool> {
    let py = annotation.py();
    // `dict` for `dict[str, int]` and the like.
    let origin = py
        .import("typing")?
        .call_method1("get_origin", (annotation,))?;
    let class = if origin.is_none() {
        annotation
    } else {
        &origin
    };
    let Ok(class) = class.cast::<PyType>() else {
        return Ok(false);
    };
    for base in [
        py.get_type::<PyDict>(),
        py.get_type::<PyList>(),
        py.get_type::<PyTuple>(),
    ] {
        if class.is_subclass(&base)? {
            return Ok(true);
        }
    }
    // Pydantic is optional: without it having been imported there are no models.
    let modules = py.import("sys")?.getattr("modules")?;
    let pydantic = modules.call_method1("get", ("pydantic",))?;
    if pydantic.is_none() {
        return Ok(false);
    }
    class.is_subclass(&pydantic.getattr("BaseModel")?)
}

/// What results annotated like this are stored as by `persist` nodes, beyond the
/// primitive types: data frames, numpy arrays, PIL images and what is
/// structured.
fn stored_as(annotation: &Bound<'_, PyAny>) -> PyResult<Option<ResultKind>> {
    let py = annotation.py();
    match annotation_text(annotation)?.as_str() {
        text if is_dataframe(text) => return Ok(Some(ResultKind::Frame)),
        PIL_IMAGE => return Ok(Some(ResultKind::Picture)),
        // Not stored: that would lose its overlays.
        PLEXURE_IMAGE => return Ok(None),
        _ => {}
    }
    // Not stored either: it is a function.
    if plexure_core::plugin::claimed(&annotation_text(annotation)?).is_some() {
        return Ok(None);
    }
    // Numpy is optional: without it having been imported there are no arrays.
    let modules = py.import("sys")?.getattr("modules")?;
    let numpy = modules.call_method1("get", ("numpy",))?;
    if !numpy.is_none() {
        // `NDArray[...]` is an alias of `ndarray[...]`, in some versions of
        // numpy one which is only worked out on request.
        let mut class = annotation.clone();
        let typing = py.import("typing")?;
        for _ in 0..4 {
            let origin = typing.call_method1("get_origin", (&class,))?;
            let of = if origin.is_none() { &class } else { &origin };
            if let Ok(value) = of.getattr("__value__") {
                class = value;
            } else if origin.is_none() {
                break;
            } else {
                class = origin;
            }
        }
        if class.is(&numpy.getattr("ndarray")?) {
            return Ok(Some(ResultKind::Array));
        }
    }
    Ok(is_structured(annotation)?.then_some(ResultKind::Structured))
}

/// The `persist` argument of `node`: `bool`, `"file"`, `"inline"` or `"compress"`;
/// `None` if nothing is to be kept.
fn persist_mode(persist: Option<&Bound<'_, PyAny>>) -> PyResult<Option<PersistMode>> {
    const WRONG: &str = "persist must be True, False, \"file\", \"inline\" or \"compress\"";
    let Some(persist) = persist else {
        return Ok(None);
    };
    if let Ok(persist) = persist.cast::<PyBool>() {
        return Ok(persist.is_true().then_some(PersistMode::Auto));
    }
    let Ok(text) = persist.cast::<PyString>() else {
        return Err(PyTypeError::new_err(WRONG));
    };
    match text.to_str()? {
        "file" => Ok(Some(PersistMode::File)),
        "inline" => Ok(Some(PersistMode::Inline)),
        "compress" => Ok(Some(PersistMode::Compress)),
        _ => Err(PyValueError::new_err(WRONG)),
    }
}

/// An explicitly defined parameter, which can be bound to inputs of several nodes.
/// All of them then see the same value. A node can also return one, to say what
/// its parameter is like.
#[pyclass(module = "plexure", frozen)]
struct Parameter {
    #[pyo3(get)]
    name: Option<String>,
    ty: String,
    choice: Option<Choice>,
    limits: Limits,
    epoch: u64,
    /// Set once something is bound to it, which adds it to the graph.
    id: Mutex<Option<ParamId>>,
}

/// The keyword arguments of `Parameter` which say what its values have to be.
struct Given<'a, 'py> {
    min: Option<&'a Bound<'py, PyAny>>,
    max: Option<&'a Bound<'py, PyAny>>,
    step: Option<&'a Bound<'py, PyAny>>,
    min_length: Option<&'a Bound<'py, PyAny>>,
    max_length: Option<&'a Bound<'py, PyAny>>,
    choices: Option<&'a Bound<'py, PyAny>>,
    default: Option<&'a Bound<'py, PyAny>>,
    description: Option<&'a str>,
    extensions: Option<&'a Bound<'py, PyAny>>,
    path_type: Option<&'a str>,
    keep_recent: Option<&'a Bound<'py, PyAny>>,
    enable_search: bool,
}

/// `value` of type `ty` as it would be entered; `what` names it in errors.
fn entered(ty: ValueType, value: &Bound<'_, PyAny>, what: &str) -> PyResult<String> {
    let py = value.py();
    let wrong = |expected: &str| -> PyResult<String> {
        Err(PyTypeError::new_err(format!(
            "{what} must be {expected}, not {}",
            value.get_type().qualname()?
        )))
    };
    let is_bool = value.is_instance_of::<PyBool>();
    match ty {
        ValueType::Int => {
            // Also the integers of numpy.
            let index = py.import("operator")?.getattr("index")?;
            match index.call1((value,)) {
                Ok(number) if !is_bool => number.str()?.extract(),
                _ => wrong("an int"),
            }
        }
        ValueType::Float => {
            let text = value.is_instance_of::<PyString>();
            match value.extract::<f64>() {
                Ok(number) if !is_bool && !text => {
                    if number.is_nan() {
                        return Err(PyValueError::new_err(format!("{what} must not be NaN")));
                    }
                    PyFloat::new(py, number).repr()?.extract()
                }
                _ => wrong("a float"),
            }
        }
        ValueType::Bool => match value.extract::<bool>() {
            Ok(flag) => Ok(flag.to_string()),
            Err(_) => wrong("a bool"),
        },
        ValueType::Str => match value.cast::<PyString>() {
            Ok(text) => text.extract(),
            Err(_) => wrong("a str"),
        },
        ValueType::Path => match path_text(value) {
            Some(text) => Ok(text),
            None => wrong("a pathlib.Path or a str"),
        },
    }
}

/// The labels and values of `choices`: a list of values, or a dict from labels
/// to them.
fn value_choices(ty: ValueType, choices: &Bound<'_, PyAny>) -> PyResult<Vec<ValueChoice>> {
    if let Ok(dict) = choices.cast::<PyDict>() {
        return dict
            .iter()
            .map(|(label, value)| {
                let label = label
                    .cast::<PyString>()
                    .map_err(|_| PyTypeError::new_err("the keys of choices must be str"))?
                    .extract()?;
                let value = entered(ty, &value, "a choice")?;
                Ok(ValueChoice { label, value })
            })
            .collect();
    }
    if !choices.is_instance_of::<PyList>() && !choices.is_instance_of::<PyTuple>() {
        return Err(PyTypeError::new_err("choices must be a list or a dict"));
    }
    let values = choices
        .try_iter()?
        .map(|value| entered(ty, &value?, "a choice"))
        .collect::<PyResult<Vec<_>>>()?;
    if values.iter().collect::<HashSet<_>>().len() != values.len() {
        return Err(PyValueError::new_err("the choices must be different"));
    }
    // As plain as can be, like those of a `Literal`.
    let repr = |value: &String| -> PyResult<String> {
        let py = choices.py();
        match ty {
            ValueType::Str | ValueType::Path => PyString::new(py, value).repr()?.extract(),
            ValueType::Bool => Ok(if value == "true" { "True" } else { "False" }.into()),
            ValueType::Float | ValueType::Int => Ok(value.clone()),
        }
    };
    let mut labels = values
        .iter()
        .map(|value| match ty {
            ValueType::Str | ValueType::Path if !value.is_empty() => Ok(value.clone()),
            _ => repr(value),
        })
        .collect::<PyResult<Vec<_>>>()?;
    if labels.iter().collect::<HashSet<_>>().len() != labels.len() {
        labels = values.iter().map(repr).collect::<PyResult<_>>()?;
    }
    Ok(labels
        .into_iter()
        .zip(values)
        .map(|(label, value)| ValueChoice { label, value })
        .collect())
}

/// The `extensions` and `path_type` of a `pathlib.Path`.
fn path_limits(
    limits: &mut Limits,
    given: &Given<'_, '_>,
    allowed: &impl Fn(&str, &[ValueType]) -> PyResult<ValueType>,
) -> PyResult<()> {
    let said = [
        ("extensions", given.extensions.is_some()),
        ("path_type", given.path_type.is_some()),
    ];
    for (name, _) in said.into_iter().filter(|&(_, said)| said) {
        allowed(name, &[ValueType::Path])?;
        if given.choices.is_some() {
            return Err(PyTypeError::new_err(format!(
                "choices cannot be combined with {name}"
            )));
        }
    }
    limits.path_type = match given.path_type {
        None => None,
        Some("file") => Some(PathType::File),
        Some("directory") => Some(PathType::Directory),
        Some("both") => Some(PathType::Both),
        Some(other) => {
            return Err(PyValueError::new_err(format!(
                "path_type must be \"file\", \"directory\" or \"both\", not {other:?}"
            )));
        }
    };
    let Some(extensions) = given.extensions else {
        return Ok(());
    };
    let wrong = || PyTypeError::new_err("extensions must be a str or a list of them");
    // One alone needs no list.
    let extensions: Vec<String> = match extensions.cast::<PyString>() {
        Ok(one) => vec![one.extract()?],
        Err(_) => extensions
            .try_iter()
            .map_err(|_| wrong())?
            .map(|e| e?.extract().map_err(|_| wrong()))
            .collect::<PyResult<_>>()?,
    };
    if limits.path_type == Some(PathType::Directory) {
        return Err(PyValueError::new_err(
            "extensions are of files, so cannot be used with path_type=\"directory\"",
        ));
    }
    for extension in extensions {
        let bare = extension.strip_prefix('.').unwrap_or(&extension);
        if bare.is_empty() || bare.contains(['/', '*']) {
            return Err(PyValueError::new_err(format!(
                "{extension:?} is not an extension, such as \".csv\""
            )));
        }
        let extension = format!(".{bare}");
        if !limits.extensions.contains(&extension) {
            limits.extensions.push(extension);
        }
    }
    if limits.extensions.is_empty() {
        return Err(PyValueError::new_err("extensions must not be empty"));
    }
    Ok(())
}

/// How many values `keep_recent` asks to keep: `True` or an `int`.
fn keep_recent(
    given: &Given<'_, '_>,
    allowed: &impl Fn(&str, &[ValueType]) -> PyResult<ValueType>,
) -> PyResult<Option<u32>> {
    let Some(keep) = given.keep_recent else {
        return Ok(None);
    };
    let count = if let Ok(flag) = keep.cast::<PyBool>() {
        if !flag.is_true() {
            return Ok(None);
        }
        DEFAULT_RECENT
    } else if keep.is_instance_of::<PyInt>() {
        keep.extract::<u32>()
            .ok()
            .filter(|&count| count > 0)
            .ok_or_else(|| PyValueError::new_err("keep_recent must be positive"))?
    } else {
        return Err(PyTypeError::new_err("keep_recent must be a bool or an int"));
    };
    allowed("keep_recent", &[ValueType::Str, ValueType::Path])?;
    if given.choices.is_some() {
        return Err(PyTypeError::new_err(
            "choices cannot be combined with keep_recent",
        ));
    }
    Ok(Some(count))
}

/// What `given` says about a parameter of type `ty` (as text).
fn limits_of(
    py: Python<'_>,
    ty: &str,
    choice: Option<&Choice>,
    given: &Given<'_, '_>,
) -> PyResult<Limits> {
    let value_type = ValueType::from_annotation(ty).filter(|_| choice.is_none());
    let ranged = [("min", given.min), ("max", given.max), ("step", given.step)];
    let lengths = [
        ("min_length", given.min_length),
        ("max_length", given.max_length),
    ];
    let allowed = |name: &str, types: &[ValueType]| match value_type {
        Some(t) if types.contains(&t) => Ok(t),
        _ => Err(PyTypeError::new_err(format!(
            "{name} cannot be used with a parameter of type {ty}"
        ))),
    };
    let mut limits = Limits {
        description: given.description.and_then(plexure_core::doc::clean),
        ..Limits::default()
    };

    if let Some(choices) = given.choices {
        if let Some((name, _)) = ranged.iter().chain(&lengths).find(|(_, v)| v.is_some()) {
            return Err(PyTypeError::new_err(format!(
                "choices cannot be combined with {name}"
            )));
        }
        use ValueType::{Bool, Float, Int, Path, Str};
        let t = allowed("choices", &[Float, Int, Bool, Str, Path])?;
        limits.choices = Some(value_choices(t, choices)?);
    }
    path_limits(&mut limits, given, &allowed)?;
    limits.keep_recent = keep_recent(given, &allowed)?;
    if given.enable_search {
        let strings = match (given.choices, choice) {
            // The keys of a dict are what is shown.
            (Some(choices), _) => {
                choices.is_instance_of::<PyDict>()
                    || matches!(value_type, Some(ValueType::Str | ValueType::Path))
            }
            (None, Some(choice)) => choice.shows_strings(py)?,
            (None, None) => limits.keep_recent.is_some(),
        };
        if !strings {
            return Err(PyTypeError::new_err(format!(
                "enable_search needs choices which are shown as strings (those of a str, \
                 pathlib.Path, enum, flag or str Literal, or the keys of a dict) or \
                 keep_recent; a parameter of type {ty} has neither"
            )));
        }
        limits.enable_search = true;
    }

    for (name, value) in ranged {
        let Some(value) = value else { continue };
        let t = allowed(name, &[ValueType::Float, ValueType::Int])?;
        let text = entered(t, value, name)?;
        match name {
            "min" => limits.min = Some(text),
            "max" => limits.max = Some(text),
            _ => {
                let positive =
                    plexure_core::value::compare(t, &text, "0") == Some(Ordering::Greater);
                if !positive || text == "inf" {
                    return Err(PyValueError::new_err("step must be positive"));
                }
                limits.step = Some(text);
            }
        }
    }
    if let (Some(min), Some(max), Some(t)) = (&limits.min, &limits.max, value_type)
        && plexure_core::value::compare(t, min, max) == Some(Ordering::Greater)
    {
        return Err(PyValueError::new_err("min must not be more than max"));
    }

    for (name, value) in lengths {
        let Some(value) = value else { continue };
        allowed(name, &[ValueType::Str])?;
        let length = entered(ValueType::Int, value, name)?
            .parse::<u64>()
            .map_err(|_| PyValueError::new_err(format!("{name} must not be negative")))?;
        match name {
            "min_length" => limits.min_length = Some(length),
            _ => limits.max_length = Some(length),
        }
    }
    if limits
        .min_length
        .zip(limits.max_length)
        .is_some_and(|(a, b)| a > b)
    {
        return Err(PyValueError::new_err(
            "min_length must not be more than max_length",
        ));
    }

    if let Some(default) = given.default {
        let refused = |why: String| PyValueError::new_err(format!("default: {why}"));
        limits.default = Some(match (choice, value_type) {
            (Some(choice), _) => choice
                .default_text(default)?
                .ok_or_else(|| refused(format!("it is not a value of {ty}")))?,
            (None, Some(t)) => {
                // Of a dict, the default may be a key (which wins) or a value.
                let key = match (&limits.choices, given.choices) {
                    (Some(list), Some(source)) if source.is_instance_of::<PyDict>() => default
                        .cast::<PyString>()
                        .ok()
                        .and_then(|s| s.extract::<String>().ok())
                        .filter(|s| list.iter().any(|c| &c.label == s)),
                    _ => None,
                };
                if let Some(key) = key {
                    key
                } else if let Some(list) = &limits.choices {
                    let by_key = || {
                        let keys: Vec<_> = list.iter().map(|c| c.label.as_str()).collect();
                        format!("it is not one of the choices ({})", keys.join(", "))
                    };
                    let value = entered(t, default, "default").map_err(|_| refused(by_key()))?;
                    limits.entry(t, &value).ok_or_else(|| refused(by_key()))?
                } else {
                    let value = entered(t, default, "default")?;
                    limits.parse(Kind::Value(t), &value).map_err(refused)?
                }
            }
            (None, None) => {
                return Err(PyTypeError::new_err(format!(
                    "default cannot be used with a parameter of type {ty}"
                )));
            }
        });
    }
    Ok(limits)
}

#[pymethods]
impl Parameter {
    /// Parameters are made with their type, as `Parameter[int](...)`.
    #[new]
    #[pyo3(signature = (*_args, **_kwargs))]
    fn new(_args: &Bound<'_, PyTuple>, _kwargs: Option<&Bound<'_, PyDict>>) -> PyResult<Self> {
        Err(PyTypeError::new_err(
            "a parameter is made with its type in brackets: Parameter[T](name, ...), \
             such as Parameter[int](\"count\")",
        ))
    }

    /// What `Parameter[T](...)` calls, with `T` as `ty`.
    #[staticmethod]
    #[pyo3(signature = (
        ty, name=None, *, min=None, max=None, step=None, min_length=None, max_length=None,
        choices=None, default=None, description=None, extensions=None, path_type=None,
        keep_recent=None, enable_search=false
    ))]
    #[allow(clippy::too_many_arguments)]
    fn _of(
        ty: &Bound<'_, PyAny>,
        name: Option<String>,
        min: Option<&Bound<'_, PyAny>>,
        max: Option<&Bound<'_, PyAny>>,
        step: Option<&Bound<'_, PyAny>>,
        min_length: Option<&Bound<'_, PyAny>>,
        max_length: Option<&Bound<'_, PyAny>>,
        choices: Option<&Bound<'_, PyAny>>,
        default: Option<&Bound<'_, PyAny>>,
        description: Option<&str>,
        extensions: Option<&Bound<'_, PyAny>>,
        path_type: Option<&str>,
        keep_recent: Option<&Bound<'_, PyAny>>,
        enable_search: bool,
    ) -> PyResult<Self> {
        let py = ty.py();
        let choice = Choice::of(ty)?;
        let ty = annotation_text(ty)?;
        let given = Given {
            min,
            max,
            step,
            min_length,
            max_length,
            choices,
            default,
            description,
            extensions,
            path_type,
            keep_recent,
            enable_search,
        };
        let limits = limits_of(py, &ty, choice.as_ref(), &given)?;
        Ok(Self {
            name,
            ty,
            choice,
            limits,
            epoch: global().epoch,
            id: Mutex::new(None),
        })
    }

    /// `Parameter[int]`, to make one and to annotate nodes returning one.
    #[classmethod]
    fn __class_getitem__<'py>(
        cls: &Bound<'py, PyType>,
        item: &Bound<'py, PyAny>,
    ) -> PyResult<Bound<'py, PyAny>> {
        let alias = cls
            .py()
            .import("plexure._alias")?
            .getattr("ParameterAlias")?;
        alias.call1((cls, item))
    }

    /// The parameter's type, as text.
    #[getter]
    #[pyo3(name = "type")]
    fn type_text(&self) -> &str {
        &self.ty
    }

    /// What it is like, as JSON, being what a node annotated to return
    /// `annotation` returned (used by the worker).
    fn _returned(&self, annotation: &str) -> PyResult<String> {
        if self.name.is_some() {
            return Err(PyValueError::new_err(
                "a returned Parameter cannot have a name: it has that of its node",
            ));
        }
        let returned = format!("Parameter[{}]", self.ty);
        if returned != annotation && format!("{returned} | None") != annotation {
            return Err(PyTypeError::new_err(format!(
                "the node is annotated to return {annotation}, but returned Parameter[{}]",
                self.ty
            )));
        }
        Ok(self.limits.to_json())
    }

    fn __repr__(&self) -> String {
        let mut parts: Vec<String> = Vec::new();
        parts.extend(self.name.as_ref().map(|name| format!("{name:?}")));
        let limits = &self.limits;
        let said =
            |name: &str, value: &Option<String>| value.as_ref().map(|v| format!("{name}={v}"));
        parts.extend(said("min", &limits.min));
        parts.extend(said("max", &limits.max));
        parts.extend(said("step", &limits.step));
        parts.extend(limits.min_length.map(|n| format!("min_length={n}")));
        parts.extend(limits.max_length.map(|n| format!("max_length={n}")));
        if let Some(choices) = &limits.choices {
            let labels: Vec<&str> = choices.iter().map(|c| c.label.as_str()).collect();
            parts.push(format!("choices={labels:?}"));
        }
        parts.extend(said("default", &limits.default));
        if !limits.extensions.is_empty() {
            parts.push(format!("extensions={:?}", limits.extensions));
        }
        parts.extend(limits.path_type.map(|t| {
            let name = match t {
                PathType::File => "file",
                PathType::Directory => "directory",
                PathType::Both => "both",
            };
            format!("path_type={name:?}")
        }));
        parts.extend(limits.keep_recent.map(|n| format!("keep_recent={n}")));
        if limits.enable_search {
            parts.push("enable_search=True".to_owned());
        }
        format!("Parameter[{}]({})", self.ty, parts.join(", "))
    }
}

impl Parameter {
    /// As the graph is to have it, and its values.
    fn spec(&self, py: Python<'_>) -> (GraphParameter, Values) {
        let mut parameter = GraphParameter::new(self.ty.clone(), self.name.clone());
        parameter.choices = self.choice.as_ref().map(|c| c.choices.clone());
        parameter.limits = self.limits.clone();
        let values = self.choice.as_ref().map(|choice| choice.clone_values(py));
        (parameter, values)
    }
}

/// The values of a parameter or input with choices.
type Values = Option<Vec<Py<PyAny>>>;

/// The parameters a node to be added brings with it: they are only in the graph
/// once it is.
struct Staged<'a> {
    /// The id the first one gets.
    first: ParamId,
    parameters: Vec<GraphParameter>,
    values: Vec<Values>,
    /// Those made with `Parameter()`, to be told their id.
    made: Vec<(&'a Parameter, ParamId)>,
}

impl<'a> Staged<'a> {
    fn new(g: &Global) -> Self {
        Self {
            first: g.graph.next_parameter(),
            parameters: Vec::new(),
            values: Vec::new(),
            made: Vec::new(),
        }
    }

    fn push(&mut self, parameter: GraphParameter, values: Values) -> ParamId {
        let id = ParamId(self.first.0 + self.parameters.len());
        self.parameters.push(parameter);
        self.values.push(values);
        id
    }

    /// The id of `parameter`, if it is in the graph or about to be.
    fn found(&self, parameter: &Parameter) -> Option<ParamId> {
        let found = *parameter.id.lock().unwrap_or_else(PoisonError::into_inner);
        let staged = self.made.iter().find(|(p, _)| std::ptr::eq(*p, parameter));
        found.or(staged.map(|&(_, id)| id))
    }

    /// The id of `parameter`, which it gets now if it is not in the graph yet.
    fn parameter(&mut self, py: Python<'_>, parameter: &'a Parameter) -> ParamId {
        if let Some(id) = self.found(parameter) {
            return id;
        }
        let (spec, values) = parameter.spec(py);
        let id = self.push(spec, values);
        self.made.push((parameter, id));
        id
    }

    /// The same of what is to be set; `None` for a node which defines nothing,
    /// which [`Target::of`] refuses.
    fn target(&mut self, py: Python<'_>, target: &'a Target) -> Option<ParamId> {
        match target {
            Target::Node(n) => n.get().parameter,
            Target::Parameter(p) => Some(self.parameter(py, p.get())),
        }
    }

    /// Once the node and the parameters are in the graph.
    fn commit(self, g: &mut Global) {
        for (parameter, id) in self.made {
            *parameter.id.lock().unwrap_or_else(PoisonError::into_inner) = Some(id);
        }
        g.parameter_values.extend(self.values);
    }
}

/// A node of the compute graph, created by the `node` decorator. Calling it calls
/// the decorated function.
#[pyclass(module = "plexure", frozen)]
struct Node {
    id: NodeId,
    epoch: u64,
    func: Py<PyAny>,
    #[pyo3(get)]
    name: String,
    /// The parameter it says what is like, if it returns one.
    parameter: Option<ParamId>,
    /// What it was decorated with, to make more of it.
    declared: Arc<Declaration>,
    /// Of a library: not in the graph, so `id` and `epoch` are of none.
    library: bool,
}

impl Node {
    /// A node of a library.
    fn declaration(py: Python<'_>, declared: Declaration, name: String) -> Self {
        Self {
            id: NodeId(usize::MAX),
            epoch: u64::MAX,
            func: declared.bound.func.clone_ref(py),
            name,
            parameter: None,
            declared: Arc::new(declared),
            library: true,
        }
    }

    /// Whether it defines a parameter.
    fn defines(&self) -> bool {
        self.parameter.is_some() || (self.library && self.declared.defines.is_some())
    }
}

#[pymethods]
impl Node {
    #[pyo3(signature = (*args, **kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(self.func.bind(py).call(args, kwargs)?.unbind())
    }

    /// The decorated function.
    #[getter]
    fn func(&self, py: Python<'_>) -> Py<PyAny> {
        self.func.clone_ref(py)
    }

    fn __repr__(&self) -> String {
        format!("<plexure.Node {}>", self.name)
    }

    /// A new node computing the same function, with `inputs` bound as by
    /// `bind`, called `name`. See `plexure.library`.
    #[pyo3(signature = (*, name=None, **inputs))]
    fn with_inputs(
        slf: &Bound<'_, Self>,
        name: Option<String>,
        inputs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<Node>> {
        library::with_inputs(slf, name, inputs)
    }
}

/// What an input bound to it is: to be connected by `with_inputs`, and no
/// parameter. A node with one not connected is not computed.
#[pyclass(module = "plexure", frozen, name = "Input")]
struct ToConnect {}

#[pymethods]
impl ToConnect {
    #[new]
    fn new() -> Self {
        Self {}
    }

    fn __repr__(&self) -> &'static str {
        "Input()"
    }
}

/// A function setting a parameter, as `setter` gives it to `bind`.
#[pyclass(module = "plexure", frozen, name = "Setter")]
struct Setter {
    target: Target,
}

#[pymethods]
impl Setter {
    fn __repr__(&self) -> String {
        match &self.target {
            Target::Node(n) => format!("setter({})", n.get().name),
            Target::Parameter(p) => format!("setter({})", p.get().__repr__()),
        }
    }
}

/// Binds an input to a function which sets `target`, an explicit parameter or a
/// node returning one, for callbacks of plots:
/// `@bind(choose=setter(sample))`.
#[pyfunction]
fn setter(target: &Bound<'_, PyAny>) -> PyResult<Setter> {
    Ok(Setter {
        target: Target::of("`setter`", target)?,
    })
}

/// What one branch of `conditional` gives.
enum BranchOf {
    Node(Py<Node>),
    /// A `Parameter`, or a node defining one.
    Parameter(Target),
    /// A value Python keeps, as `values` of [`ConditionalSource`] has it.
    Constant,
}

/// What `conditional` gives to `bind`: sources, and what chooses one.
#[pyclass(module = "plexure", frozen, name = "Conditional")]
struct ConditionalSource {
    /// What chooses: a parameter, or the result of a node; none if the input
    /// chooses itself.
    condition: Option<Condition>,
    /// Each with the value of the condition which chooses it.
    branches: Vec<(String, BranchOf)>,
    /// What the branches are for the function, by position: the value of a
    /// constant, else `None`.
    values: Vec<Py<PyAny>>,
    /// Whether some value the condition can have is known not to choose one: the
    /// input has to be able to do without. Where the values are not known
    /// (numbers and text), it is an error when it happens.
    gaps: bool,
}

impl ConditionalSource {
    /// What an input which chooses by itself offers: its branches.
    fn selector(&self, py: Python<'_>) -> Option<Choice> {
        self.condition.is_none().then(|| Choice {
            choices: Choices {
                options: self
                    .branches
                    .iter()
                    .map(|(label, _)| label.clone())
                    .collect(),
                multiple: false,
            },
            values: self.values.iter().map(|v| v.clone_ref(py)).collect(),
        })
    }
}

/// What decides which branch of a `conditional` is in use.
enum Condition {
    /// The value of a parameter, or of the one a node returns.
    Target(Target),
    /// The result of a node returning a plain value.
    Result(Py<Node>),
}

impl Condition {
    /// `value`, given as the condition.
    fn of(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        let what = "the condition of `conditional`";
        if let Ok(node) = value.cast::<Node>()
            && !node.get().defines()
        {
            if node.get().library && node.get().declared.decider.is_some() {
                return Ok(Self::Result(node.clone().unbind()));
            }
            let g = global();
            let node = node.get();
            let decider = g.deciders.get(node.id.0).and_then(Option::as_ref);
            if node.epoch == g.epoch && decider.is_some() {
                return Ok(Self::Result(value.cast::<Node>()?.clone().unbind()));
            }
            return Err(PyTypeError::new_err(format!(
                "{what} can only be a Parameter, a node returning one, or a node returning \
                 a bool, int, str, enum or Literal, not {}",
                value.repr()?
            )));
        }
        Target::of(what, value).map(Self::Target)
    }

    /// The type, as text.
    fn ty(&self, py: Python<'_>) -> Option<String> {
        match self {
            Self::Target(target) => target.ty(py),
            Self::Result(node) if node.get().library => {
                let decider = node.get().declared.decider.as_ref();
                decider.map(|(ty, _)| ty.clone())
            }
            Self::Result(node) => {
                let g = global();
                let decider = g.deciders.get(node.get().id.0)?.as_ref()?;
                Some(decider.ty.clone())
            }
        }
    }

    /// The values of an enum or `Literal`.
    fn choice(&self, py: Python<'_>) -> Option<Choice> {
        match self {
            Self::Target(target) => target.choice(py),
            Self::Result(node) if node.get().library => {
                let (_, choice) = node.get().declared.decider.as_ref()?;
                choice.as_ref().map(|c| c.clone_ref(py))
            }
            Self::Result(node) => {
                let g = global();
                let decider = g.deciders.get(node.get().id.0)?.as_ref()?;
                decider.choice.as_ref().map(|c| c.clone_ref(py))
            }
        }
    }
}

impl Target {
    /// The type of the parameter, as text.
    fn ty(&self, py: Python<'_>) -> Option<String> {
        match self {
            Self::Node(n) if n.get().library => {
                let defines = n.get().declared.defines.as_ref();
                defines.map(|(ty, ..)| ty.clone())
            }
            Self::Node(n) => {
                let node = n.get();
                defined(py, node, node.parameter?).map(|(ty, _)| ty)
            }
            Self::Parameter(p) => Some(p.get().ty.clone()),
        }
    }
}

/// What `value` is as a branch: a node, a parameter, or else (if `constant`)
/// a value of Python's.
fn branch_of(value: &Bound<'_, PyAny>, constant: bool) -> PyResult<BranchOf> {
    if let Ok(parameter) = value.cast::<Parameter>() {
        return Ok(BranchOf::Parameter(Target::Parameter(
            parameter.clone().unbind(),
        )));
    }
    if let Ok(node) = value.cast::<Node>() {
        return Ok(if node.get().defines() {
            BranchOf::Parameter(Target::Node(node.clone().unbind()))
        } else {
            BranchOf::Node(node.clone().unbind())
        });
    }
    if constant {
        return Ok(BranchOf::Constant);
    }
    Err(PyTypeError::new_err(format!(
        "`conditional` with one source needs a node or a Parameter, not {}: constants go \
         in a mapping or a list",
        value.repr()?
    )))
}

/// The text of the value of the condition which `key` stands for: a name of
/// an enum or `Literal` value, the text of an int or str, `true` or `false`.
fn key_label(key: &Bound<'_, PyAny>, ty: &str, choice: Option<&Choice>) -> PyResult<String> {
    let py = key.py();
    if let Some(choice) = choice {
        for (value, option) in choice.values.iter().zip(&choice.choices.options) {
            if value.bind(py).eq(key)? {
                return Ok(option.clone());
            }
        }
        return Err(PyValueError::new_err(format!(
            "{} is not one of the values of the condition ({})",
            key.repr()?,
            choice.choices.options.join(", ")
        )));
    }
    let wrong = || {
        PyTypeError::new_err(format!(
            "the key {} cannot be a value of a condition of type {ty}",
            key.repr().map_or_else(|_| "?".into(), |r| r.to_string())
        ))
    };
    match ty {
        "bool" if key.is_instance_of::<PyBool>() => Ok(if key.extract::<bool>()? {
            "true"
        } else {
            "false"
        }
        .into()),
        "int" if key.is_instance_of::<PyInt>() && !key.is_instance_of::<PyBool>() => {
            Ok(key.str()?.to_string())
        }
        "str" if key.is_instance_of::<PyString>() => Ok(key.extract()?),
        "bool" | "int" | "str" => Err(wrong()),
        _ => Err(PyTypeError::new_err(format!(
            "a condition can be a Parameter of type bool, int, str, an enum or a Literal, \
             not {ty}"
        ))),
    }
}

/// The name of a source, for the list of options.
fn option_label(value: &Bound<'_, PyAny>, branch: &BranchOf) -> PyResult<String> {
    match branch {
        BranchOf::Node(n) => Ok(n.get().name.clone()),
        BranchOf::Parameter(Target::Node(n)) => Ok(n.get().name.clone()),
        BranchOf::Parameter(Target::Parameter(p)) => p.get().name.clone().ok_or_else(|| {
            PyValueError::new_err(
                "a Parameter which is an option needs a name: Parameter[type](name)",
            )
        }),
        BranchOf::Constant => match value.cast::<PyString>() {
            Ok(text) => Ok(text.to_string()),
            Err(_) => Ok(value.repr()?.to_string()),
        },
    }
}

/// Binds an input to one of several sources, by the value of a parameter, and
/// only that one is computed: `@bind(x=conditional(source, flag))` gives it
/// `source` where the `bool` Parameter `flag` is true, and else `None` (or
/// its default); `conditional({"a": node_a, "b": 3}, which)` where the value of
/// `which` is a key; `conditional([node_a, node_b])` leaves the choice to the
/// user, as a parameter of the input.
#[pyfunction]
#[pyo3(signature = (source, condition=None))]
fn conditional(
    py: Python<'_>,
    source: &Bound<'_, PyAny>,
    condition: Option<&Bound<'_, PyAny>>,
) -> PyResult<ConditionalSource> {
    let mapping = py.import("collections.abc")?.getattr("Mapping")?;
    let target = |condition: Option<&Bound<'_, PyAny>>| -> PyResult<Condition> {
        let condition = condition.ok_or_else(|| {
            PyTypeError::new_err(
                "`conditional` needs a condition: a Parameter, or a node returning one \
                 or a plain value",
            )
        })?;
        Condition::of(condition)
    };
    let none = || py.None();
    let mut branches = Vec::new();
    let mut values = Vec::new();
    if source.is_instance(&mapping)? && condition.is_none() {
        // Chosen by the user, as with a list, by the names of the keys.
        for item in source.call_method0("items")?.try_iter()? {
            let (key, value): (Bound<'_, PyAny>, Bound<'_, PyAny>) = item?.extract()?;
            let label = match key.cast::<PyString>() {
                Ok(text) => text.to_string(),
                Err(_) => key.str()?.to_string(),
            };
            if branches.iter().any(|(l, _)| *l == label) {
                return Err(PyValueError::new_err(format!(
                    "two of the keys are called `{label}`"
                )));
            }
            let branch = branch_of(&value, true)?;
            values.push(match branch {
                BranchOf::Constant => value.clone().unbind(),
                _ => none(),
            });
            branches.push((label, branch));
        }
        if branches.is_empty() {
            return Err(PyValueError::new_err(
                "`conditional` needs at least one source",
            ));
        }
        return Ok(ConditionalSource {
            condition: None,
            branches,
            values,
            gaps: false,
        });
    }
    if source.is_instance(&mapping)? {
        let condition = target(condition)?;
        let ty = condition.ty(py).unwrap_or_default();
        let choice = condition.choice(py);
        if choice.as_ref().is_some_and(|c| c.choices.multiple) {
            return Err(PyTypeError::new_err(
                "flags cannot be the condition of `conditional`",
            ));
        }
        for item in source.call_method0("items")?.try_iter()? {
            let (key, value): (Bound<'_, PyAny>, Bound<'_, PyAny>) = item?.extract()?;
            let label = key_label(&key, &ty, choice.as_ref())?;
            let branch = branch_of(&value, true)?;
            values.push(match branch {
                BranchOf::Constant => value.clone().unbind(),
                _ => none(),
            });
            branches.push((label, branch));
        }
        let covered = |o: &str| branches.iter().any(|(label, _)| label == o);
        let gaps = match (&choice, ty.as_str()) {
            (Some(choice), _) => !choice.choices.options.iter().all(|o| covered(o)),
            (None, "bool") => !["true", "false"].into_iter().all(covered),
            _ => false,
        };
        if branches.is_empty() {
            return Err(PyValueError::new_err(
                "`conditional` needs at least one source",
            ));
        }
        return Ok(ConditionalSource {
            condition: Some(condition),
            branches,
            values,
            gaps,
        });
    }
    if source.is_instance_of::<PyList>() || source.is_instance_of::<PyTuple>() {
        if condition.is_some() {
            return Err(PyTypeError::new_err(
                "a list of options is chosen from by the user and takes no condition: \
                 use a mapping to choose by a Parameter",
            ));
        }
        for value in source.try_iter()? {
            let value = value?;
            let branch = branch_of(&value, true)?;
            let label = option_label(&value, &branch)?;
            if branches.iter().any(|(l, _)| *l == label) {
                return Err(PyValueError::new_err(format!(
                    "two of the options are called `{label}`"
                )));
            }
            values.push(match branch {
                BranchOf::Constant => value.clone().unbind(),
                _ => none(),
            });
            branches.push((label, branch));
        }
        if branches.is_empty() {
            return Err(PyValueError::new_err(
                "`conditional` needs at least one option",
            ));
        }
        return Ok(ConditionalSource {
            condition: None,
            branches,
            values,
            gaps: false,
        });
    }
    let condition = target(condition)?;
    if condition.ty(py).as_deref() != Some("bool") {
        return Err(PyTypeError::new_err(
            "`conditional` with one source needs a Parameter[bool] or a node returning a \
             bool as condition: to choose by another value, give a mapping",
        ));
    }
    branches.push(("true".to_owned(), branch_of(source, false)?));
    values.push(none());
    Ok(ConditionalSource {
        condition: Some(condition),
        branches,
        values,
        gaps: true,
    })
}

/// What a bind decoration binds an input to.
enum Source {
    /// Not bound by the user: an input annotated `plexure.SetProgress`.
    Progress,
    /// An input annotated `plexure.ShouldStop`.
    Cancel,
    /// An input annotated `plexure.Run`.
    Run,
    /// An input annotated `plexure.Parameters`.
    Parameters,
    /// `plexure.Input()`.
    Unconnected,
    Setter(Target),
    Node(Py<Node>),
    /// A node computed with some parameters set otherwise.
    Override(Py<Override>),
    Query {
        node: Py<Node>,
        what: Queried,
    },
    /// What the user entered in a table of metadata.
    Table {
        class: Py<PyAny>,
        all: bool,
    },
    Parameter(Py<Parameter>),
    /// One of several sources, by the value of a parameter.
    Conditional(Py<ConditionalSource>),
}

impl Source {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        match self {
            Self::Progress => Self::Progress,
            Self::Cancel => Self::Cancel,
            Self::Run => Self::Run,
            Self::Parameters => Self::Parameters,
            Self::Unconnected => Self::Unconnected,
            Self::Setter(t) => Self::Setter(t.clone_ref(py)),
            Self::Node(n) => Self::Node(n.clone_ref(py)),
            Self::Override(o) => Self::Override(o.clone_ref(py)),
            Self::Query { node, what } => Self::Query {
                node: node.clone_ref(py),
                what: *what,
            },
            Self::Table { class, all } => Self::Table {
                class: class.clone_ref(py),
                all: *all,
            },
            Self::Parameter(p) => Self::Parameter(p.clone_ref(py)),
            Self::Conditional(c) => Self::Conditional(c.clone_ref(py)),
        }
    }
}

/// What selecting a column of a data frame sets.
enum Target {
    /// The parameter a node defines.
    Node(Py<Node>),
    Parameter(Py<Parameter>),
}

impl Target {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        match self {
            Self::Node(n) => Self::Node(n.clone_ref(py)),
            Self::Parameter(p) => Self::Parameter(p.clone_ref(py)),
        }
    }

    fn same(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Node(a), Self::Node(b)) => a.is(b),
            (Self::Parameter(a), Self::Parameter(b)) => a.is(b),
            _ => false,
        }
    }

    /// The values of the parameter, if it is of an enum, flag or `Literal`.
    fn choice(&self, py: Python<'_>) -> Option<Choice> {
        match self {
            Self::Node(n) if n.get().library => {
                let (_, choice, _) = n.get().declared.defines.as_ref()?;
                choice.as_ref().map(|c| c.clone_ref(py))
            }
            Self::Node(n) => {
                let node = n.get();
                node.parameter.and_then(|id| defined(py, node, id)?.1)
            }
            Self::Parameter(p) => p.get().choice.as_ref().map(|c| Choice {
                choices: c.choices.clone(),
                values: c.clone_values(py),
            }),
        }
    }

    /// The epoch it is from.
    fn epoch(&self) -> u64 {
        match self {
            Self::Node(n) => n.get().epoch,
            Self::Parameter(p) => p.get().epoch,
        }
    }

    /// `value`, a key of a table of metadata: a named `Parameter` or a node
    /// returning one.
    fn key(value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(parameter) = value.cast::<Parameter>() {
            if parameter.get().name.is_none() {
                return Err(PyValueError::new_err(
                    "a parameter metadata is kept by needs a name: Parameter[type](name)",
                ));
            }
            return Ok(Self::Parameter(parameter.clone().unbind()));
        }
        match value.cast::<Node>() {
            Ok(node) if node.get().defines() => Ok(Self::Node(node.clone().unbind())),
            _ => Err(PyTypeError::new_err(format!(
                "`keys` takes parameters made with Parameter[type](name) or nodes returning \
                 one, not {}",
                value.repr()?
            ))),
        }
    }

    /// `value`, given for `what`.
    fn of(what: &str, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(parameter) = value.cast::<Parameter>() {
            return Ok(Self::Parameter(parameter.clone().unbind()));
        }
        match value.cast::<Node>() {
            Ok(node) if node.get().defines() => Ok(Self::Node(node.clone().unbind())),
            _ => Err(PyTypeError::new_err(format!(
                "{what} can only set a Parameter or a node returning one, not {}",
                value.repr()?
            ))),
        }
    }
}

/// What `@image` says about the images of a node.
struct ImageUse {
    /// How its arrays are images, if `dims` were given.
    spec: Option<ImageSpec>,
    /// The nodes whose results are drawn on them.
    overlays: Vec<Py<Node>>,
    /// The classes of the tables of metadata which can be edited on them.
    tables: Vec<Py<PyAny>>,
}

/// The Python side of a table of metadata, which the worker makes records with.
struct LayerClass {
    /// The model class.
    class: Py<PyAny>,
    /// Of a model with a shape: what the field is called, what it is passed as,
    /// and the shape's class.
    shape: Option<(String, String, Py<PyAny>)>,
    /// Of its other fields, in the order of [`Metadata::fields`]: what each is
    /// passed as, and its values if it has choices.
    fields: Vec<(String, Option<Vec<Py<PyAny>>>)>,
}

impl LayerClass {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        Self {
            class: self.class.clone_ref(py),
            shape: self
                .shape
                .as_ref()
                .map(|(name, passed, class)| (name.clone(), passed.clone(), class.clone_ref(py))),
            fields: self
                .fields
                .iter()
                .map(|(name, values)| {
                    let values = values.as_ref();
                    let values = values.map(|v| v.iter().map(|v| v.clone_ref(py)).collect());
                    (name.clone(), values)
                })
                .collect(),
        }
    }
}

impl ImageUse {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        Self {
            spec: self.spec.clone(),
            overlays: self.overlays.iter().map(|n| n.clone_ref(py)).collect(),
            tables: self.tables.iter().map(|c| c.clone_ref(py)).collect(),
        }
    }
}

/// A function with `bind`, `select`, `image` or `plot` decorations applied, waiting
/// for `node`.
#[pyclass(module = "plexure", frozen)]
struct BoundFunction {
    func: Py<PyAny>,
    bindings: Vec<(String, Source)>,
    /// Of the inputs bound with `transform`, what is applied.
    transforms: Vec<(String, Applied)>,
    select: Vec<(String, Target)>,
    image: Option<ImageUse>,
    plot: Option<PlotSettings>,
    /// `@view(plugin)` was applied.
    plugin_view: Option<PluginName>,
}

impl BoundFunction {
    /// What `decorator` (`bind`, `image` or `plot`) has to add to: `target` with the
    /// decorations it already has.
    fn from_target(target: &Bound<'_, PyAny>, decorator: &str) -> PyResult<Self> {
        let py = target.py();
        if target.is_instance_of::<Node>() {
            return Err(PyTypeError::new_err(format!(
                "`{decorator}` must be applied before `node`: put `@{decorator}(...)` below \
                 `@node()`"
            )));
        }
        if let Ok(bound) = target.cast::<BoundFunction>() {
            let bound = bound.get();
            return Ok(Self {
                func: bound.func.clone_ref(py),
                bindings: bound
                    .bindings
                    .iter()
                    .map(|(n, s)| (n.clone(), s.clone_ref(py)))
                    .collect(),
                transforms: bound
                    .transforms
                    .iter()
                    .map(|(n, a)| (n.clone(), a.clone_ref(py)))
                    .collect(),
                select: bound
                    .select
                    .iter()
                    .map(|(n, t)| (n.clone(), t.clone_ref(py)))
                    .collect(),
                image: bound.image.as_ref().map(|i| i.clone_ref(py)),
                plot: bound.plot,
                plugin_view: bound.plugin_view,
            });
        }
        // `node` says so itself.
        if !target.is_callable() && decorator != "node" {
            return Err(PyTypeError::new_err(format!(
                "`{decorator}` can only decorate a function"
            )));
        }
        Ok(Self {
            func: target.clone().unbind(),
            bindings: Vec::new(),
            transforms: Vec::new(),
            select: Vec::new(),
            image: None,
            plot: None,
            plugin_view: None,
        })
    }
}

#[pymethods]
impl BoundFunction {
    #[pyo3(signature = (*args, **kwargs))]
    fn __call__(
        &self,
        py: Python<'_>,
        args: &Bound<'_, PyTuple>,
        kwargs: Option<&Bound<'_, PyDict>>,
    ) -> PyResult<Py<PyAny>> {
        Ok(self.func.bind(py).call(args, kwargs)?.unbind())
    }
}

/// The decorator returned by `bind(...)`.
#[pyclass(module = "plexure", frozen)]
struct Bind {
    bindings: Vec<(String, Source)>,
    /// Of the inputs bound with `transform`, what is applied.
    transforms: Vec<(String, Applied)>,
}

#[pymethods]
impl Bind {
    fn __call__(&self, py: Python<'_>, target: &Bound<'_, PyAny>) -> PyResult<BoundFunction> {
        let mut function = BoundFunction::from_target(target, "bind")?;
        for (name, source) in &self.bindings {
            if function.bindings.iter().any(|(n, _)| n == name) {
                return Err(PyValueError::new_err(format!(
                    "input `{name}` is bound more than once"
                )));
            }
            function.bindings.push((name.clone(), source.clone_ref(py)));
        }
        for (name, applied) in &self.transforms {
            function
                .transforms
                .push((name.clone(), applied.clone_ref(py)));
        }
        Ok(function)
    }
}

/// The decorator returned by `select(...)`.
#[pyclass(module = "plexure", frozen)]
struct SelectDecorator {
    columns: Vec<(String, Target)>,
}

#[pymethods]
impl SelectDecorator {
    fn __call__(&self, py: Python<'_>, target: &Bound<'_, PyAny>) -> PyResult<BoundFunction> {
        let mut function = BoundFunction::from_target(target, "select")?;
        for (column, to) in &self.columns {
            if function.select.iter().any(|(c, _)| c == column) {
                return Err(PyValueError::new_err(format!(
                    "column `{column}` is selected more than once"
                )));
            }
            if function.select.iter().any(|(_, t)| t.same(to)) {
                return Err(PyValueError::new_err(format!(
                    "column `{column}` sets a parameter another column already sets"
                )));
            }
            function.select.push((column.clone(), to.clone_ref(py)));
        }
        Ok(function)
    }
}

/// Has selecting a row of the data frames the decorated node returns set
/// parameters: `@select(column=parameter)`. Apply it below `@node()`.
#[pyfunction]
#[pyo3(signature = (**columns))]
fn select(columns: Option<&Bound<'_, PyDict>>) -> PyResult<SelectDecorator> {
    let mut out: Vec<(String, Target)> = Vec::new();
    for (column, value) in columns.into_iter().flat_map(|d| d.iter()) {
        let column: String = column.extract()?;
        let target = Target::of(&format!("column `{column}`"), &value)?;
        if out.iter().any(|(_, t)| t.same(&target)) {
            return Err(PyValueError::new_err(format!(
                "column `{column}` sets a parameter another column already sets"
            )));
        }
        out.push((column, target));
    }
    if out.is_empty() {
        return Err(PyTypeError::new_err("`select` needs at least one column"));
    }
    Ok(SelectDecorator { columns: out })
}

/// The decorator returned by `image(...)`.
#[pyclass(module = "plexure", frozen)]
struct ImageDecorator {
    image: ImageUse,
}

#[pymethods]
impl ImageDecorator {
    fn __call__(&self, target: &Bound<'_, PyAny>) -> PyResult<BoundFunction> {
        let mut function = BoundFunction::from_target(target, "image")?;
        let image = self.image.clone_ref(target.py());
        if function.image.replace(image).is_some() {
            return Err(PyValueError::new_err("`image` is applied more than once"));
        }
        Ok(function)
    }
}

/// Shows the arrays the decorated node returns as images, e.g.
/// `@image(dims="BxHxWx3", vmin=0, vmax=255)`, and with `overlay`, a node or a
/// list of nodes, draws what those return on its images. Apply it below
/// `@node()`. With `annotate`, a class decorated with `metadata`, or a list of
/// them, the user can enter what those say on them: shapes drawn on the images,
/// and fields.
#[pyfunction]
#[pyo3(signature = (dims=None, vmin=None, vmax=None, *, overlay=None, annotate=None))]
fn image(
    dims: Option<&str>,
    vmin: Option<f64>,
    vmax: Option<f64>,
    overlay: Option<&Bound<'_, PyAny>>,
    annotate: Option<&Bound<'_, PyAny>>,
) -> PyResult<ImageDecorator> {
    let tables = annotate
        .map(annotation_tables)
        .transpose()?
        .unwrap_or_default();
    let overlays = overlay.map(overlay_nodes).transpose()?.unwrap_or_default();
    let spec = match dims {
        Some(dims) => Some(ImageSpec::new(dims, vmin, vmax).map_err(PyValueError::new_err)?),
        None if vmin.is_some() || vmax.is_some() => {
            return Err(PyTypeError::new_err("vmin and vmax need dims"));
        }
        None if overlays.is_empty() && tables.is_empty() => {
            return Err(PyTypeError::new_err(
                "`image` needs dims, overlay or annotate",
            ));
        }
        None => None,
    };
    Ok(ImageDecorator {
        image: ImageUse {
            spec,
            overlays,
            tables,
        },
    })
}

/// The `overlay` argument of `image`: a node, or a list of them.
fn overlay_nodes(overlay: &Bound<'_, PyAny>) -> PyResult<Vec<Py<Node>>> {
    let values = if overlay.is_instance_of::<PyList>() || overlay.is_instance_of::<PyTuple>() {
        overlay.try_iter()?.collect::<PyResult<Vec<_>>>()?
    } else {
        vec![overlay.clone()]
    };
    let mut nodes: Vec<Py<Node>> = Vec::new();
    for value in values {
        let node = match value.cast::<Node>() {
            Ok(node) if !node.get().defines() => node.clone().unbind(),
            _ => {
                return Err(PyTypeError::new_err(format!(
                    "overlay must be a node or a list of nodes, not {}",
                    value.repr()?
                )));
            }
        };
        if nodes.iter().any(|n| n.is(&node)) {
            return Err(PyValueError::new_err(format!(
                "node `{}` is given as an overlay more than once",
                node.get().name
            )));
        }
        nodes.push(node);
    }
    Ok(nodes)
}

/// A list, or the one value.
fn listed<'py>(value: &Bound<'py, PyAny>) -> PyResult<Vec<Bound<'py, PyAny>>> {
    if value.is_instance_of::<PyList>() || value.is_instance_of::<PyTuple>() {
        value.try_iter()?.collect()
    } else {
        Ok(vec![value.clone()])
    }
}

/// What a model of metadata is made of: its name, its shape if it has one, its
/// other fields, and what the worker makes records of it with.
fn table_of(
    class: &Bound<'_, PyAny>,
) -> PyResult<(String, Option<Region>, Vec<LayerField>, LayerClass)> {
    let py = class.py();
    let shapes = py.import("plexure._shapes")?;
    let kind_of = |class: &Bound<'_, PyAny>| -> PyResult<Option<ShapeKind>> {
        for (name, kind) in [
            ("Rectangle", ShapeKind::Rectangle),
            ("Point", ShapeKind::Point),
            ("Polygon", ShapeKind::Polygon),
        ] {
            if class.is(&shapes.getattr(name)?) {
                return Ok(Some(kind));
            }
        }
        Ok(None)
    };
    let models = py.import("plexure._models")?;
    if !models.call_method1("is_model", (class,))?.is_truthy()? {
        return Err(PyTypeError::new_err(format!(
            "metadata is kept by a dataclass or a pydantic model, not {}",
            class.repr()?
        )));
    }
    let name: String = class.getattr("__name__")?.extract()?;
    let described = models.call_method1("describe", (class,))?;
    type Shape<'py> = Option<(String, String, Bound<'py, PyAny>)>;
    let (shape, others): (Shape<'_>, Bound<'_, PyList>) = described.extract()?;
    let region = match &shape {
        Some((field, _, shape)) => {
            let kind = kind_of(shape)?
                .ok_or_else(|| PyTypeError::new_err(format!("{name}.{field} is not a shape")))?;
            Some(Region {
                field: field.clone(),
                shape: kind,
            })
        }
        None => None,
    };
    let mut fields = Vec::new();
    let mut values = Vec::new();
    for field in others.iter() {
        let (field, passed, annotation, default): (
            String,
            String,
            Bound<'_, PyAny>,
            Bound<'_, PyTuple>,
        ) = field.extract()?;
        let choice = Choice::of(&annotation)?;
        let ty = annotation_text(&annotation)?;
        // Paths are not among what can be entered for metadata.
        let value_type = ValueType::from_annotation(&ty).filter(|&t| t != ValueType::Path);
        if choice.is_none() && value_type.is_none() {
            return Err(PyTypeError::new_err(format!(
                "field `{field}` of the metadata model {name} is {ty}, which cannot be \
                 entered: use float, int, bool, str, an enum, a flag or a Literal, or one \
                 of plexure.Rectangle, Point and Polygon for the shape"
            )));
        }
        let default = match default.iter().next() {
            Some(default) => {
                let text = match &choice {
                    Some(choice) => choice.default_text(&default)?,
                    None => default_text(&ty, &default),
                };
                text.ok_or_else(|| {
                    PyTypeError::new_err(format!(
                        "the default of field `{field}` of {name} is not a {ty}"
                    ))
                })?
            }
            // What a new record has until something is entered.
            None => match (&choice, value_type) {
                (Some(choice), _) if choice.choices.multiple => String::new(),
                (Some(choice), _) => choice.choices.options.first().cloned().unwrap_or_default(),
                (None, Some(ValueType::Float)) => "0.0".into(),
                (None, Some(ValueType::Int)) => "0".into(),
                (None, Some(ValueType::Bool)) => "false".into(),
                (None, _) => String::new(),
            },
        };
        let (choices, of_choices) = choice.map(|c| (c.choices, c.values)).unzip();
        fields.push(LayerField {
            name: field,
            ty,
            choices,
            default,
        });
        values.push((passed, of_choices));
    }
    let class = LayerClass {
        class: class.clone().unbind(),
        shape: shape.map(|(field, passed, shape)| (field, passed, shape.unbind())),
        fields: values,
    };
    Ok((name, region, fields, class))
}

/// Gives the model what tells the graph how it is kept (see [`metadata`]).
#[pyclass(module = "plexure", frozen)]
struct MetadataDecorator {
    keys: Vec<Target>,
    many: bool,
}

#[pymethods]
impl MetadataDecorator {
    fn __call__(&self, py: Python<'_>, class: &Bound<'_, PyAny>) -> PyResult<Py<PyAny>> {
        // Said now, not when it is used.
        table_of(class)?;
        let keys = PyList::new(
            py,
            self.keys.iter().map(|k| match k {
                Target::Node(n) => n.clone_ref(py).into_any(),
                Target::Parameter(p) => p.clone_ref(py).into_any(),
            }),
        )?;
        class.setattr("__plexure_keys__", keys)?;
        class.setattr("__plexure_many__", self.many)?;
        Ok(class.clone().unbind())
    }
}

/// Declares what the user enters about what nodes show, as the fields of a
/// dataclass or pydantic model, one of which can be a shape (`Rectangle`, `Point`
/// or `Polygon`) on an image. It is kept in the database by the values of
/// `keys`, a list of `Parameter`s; with `many=True` there can be more than one
/// record for the same values, else one. Edit it with `@image(annotate=...)`,
/// read it with `query(...)`.
#[pyfunction]
#[pyo3(signature = (keys, many=false))]
fn metadata(keys: &Bound<'_, PyAny>, many: bool) -> PyResult<MetadataDecorator> {
    let mut found: Vec<Target> = Vec::new();
    for key in listed(keys)? {
        let target = Target::key(&key)?;
        if found.iter().any(|t| t.same(&target)) {
            return Err(PyValueError::new_err(
                "`keys` has a parameter more than once",
            ));
        }
        found.push(target);
    }
    Ok(MetadataDecorator { keys: found, many })
}

/// Whether `class` itself was decorated with `metadata`: a subclass is a table of
/// its own only if it is.
fn decorated(class: &Bound<'_, PyAny>) -> PyResult<bool> {
    if !class.is_instance_of::<pyo3::types::PyType>() {
        return Ok(false);
    }
    class.getattr("__dict__")?.contains("__plexure_keys__")
}

/// What `annotate` of `image` says: a class decorated with `metadata`, or a list.
fn annotation_tables(annotate: &Bound<'_, PyAny>) -> PyResult<Vec<Py<PyAny>>> {
    let mut tables: Vec<Py<PyAny>> = Vec::new();
    for class in listed(annotate)? {
        if !decorated(&class)? {
            return Err(PyTypeError::new_err(format!(
                "`annotate` takes classes decorated with plexure.metadata, not {}",
                class.repr()?
            )));
        }
        if tables.iter().any(|t| t.bind(class.py()).is(&class)) {
            return Err(PyValueError::new_err(format!(
                "`annotate` has {} more than once",
                class.getattr("__name__")?
            )));
        }
        tables.push(class.unbind());
    }
    if tables.is_empty() {
        return Err(PyTypeError::new_err("`annotate` is empty"));
    }
    Ok(tables)
}

/// A table of metadata a node is about to be added with: what its decorator
/// said, and what the model is made of.
struct TableInfo {
    class: Py<PyAny>,
    keys: Vec<Target>,
    many: bool,
    name: String,
    region: Option<Region>,
    fields: Vec<LayerField>,
    python: LayerClass,
}

impl TableInfo {
    fn of(class: &Bound<'_, PyAny>) -> PyResult<Self> {
        let keys = decorated(class)?
            .then(|| class.getattr("__plexure_keys__"))
            .transpose()?;
        let Some(keys) = keys else {
            return Err(PyTypeError::new_err(format!(
                "{} is not a table of metadata: decorate it with plexure.metadata",
                class.repr()?
            )));
        };
        let keys = listed(&keys)?
            .into_iter()
            .map(|k| Target::key(&k))
            .collect::<PyResult<Vec<_>>>()?;
        let many = class.getattr("__plexure_many__")?.is_truthy()?;
        let (name, region, fields, python) = table_of(class)?;
        Ok(Self {
            class: class.clone().unbind(),
            keys,
            many,
            name,
            region,
            fields,
            python,
        })
    }
}

/// What is queried, as `query` gives it to `bind`.
#[pyclass(module = "plexure", frozen)]
struct Query {
    /// The node whose history it is.
    node: Option<Py<Node>>,
    /// Or the class of the table of metadata, and whether of all values.
    table: Option<(Py<PyAny>, bool)>,
    /// How it was said, for `repr`.
    said: String,
}

#[pymethods]
impl Query {
    fn __repr__(&self) -> String {
        format!("query({})", self.said)
    }
}

/// Binds an input to what the database has: of a node with `persist`, all its
/// results as a Polars data frame (`query(node)`, or `query(node, "history")`);
/// or of a class decorated with `metadata`, what the user entered, as a list of
/// instances, an instance (or `None`) for one record per key, or a data frame
/// by the annotation of the input. That is of the current values of the
/// parameters it is kept by, with `all=True` (data frames only) of all.
#[pyfunction]
#[pyo3(signature = (target, what=None, *, all=false))]
fn query(target: &Bound<'_, PyAny>, what: Option<&Bound<'_, PyAny>>, all: bool) -> PyResult<Query> {
    let Ok(node) = target.cast::<Node>() else {
        return query_table(target, what, all);
    };
    let of = node.get();
    let refused = |why: &str| PyValueError::new_err(format!("`query({})`: {why}", of.name));
    // Of a library, what its node will be is looked at once it is made.
    if of.library {
        return Ok(Query {
            node: Some(node.clone().unbind()),
            table: None,
            said: format!("{}, \"history\"", of.name),
        });
    }
    let g = global();
    if of.epoch != g.epoch {
        return Err(refused("the node is from before `clear_graph`"));
    }
    let Some(found) = g.graph.node(of.id) else {
        return Err(refused("there is no such node"));
    };
    if let Some(said) = what {
        let is_history = said.is_instance_of::<PyString>() && said.extract::<&str>()? == "history";
        if !is_history {
            return Err(refused(&format!(
                "what to query is \"history\" (for a table of metadata, query the class), not {}",
                said.repr()?
            )));
        }
    }
    if all {
        return Err(refused(
            "`all` is only for tables of metadata: a history has all results",
        ));
    }
    if !found.storage.persist {
        return Err(refused("only nodes with `persist` have a history"));
    }
    if ValueType::from_annotation(&found.returns).is_none() {
        return Err(refused(
            "only nodes returning float, int, bool, str or pathlib.Path have a history",
        ));
    }
    Ok(Query {
        node: Some(node.clone().unbind()),
        table: None,
        said: format!("{}, \"history\"", of.name),
    })
}

/// `query(Table)`, see [`query`].
fn query_table(
    class: &Bound<'_, PyAny>,
    what: Option<&Bound<'_, PyAny>>,
    all: bool,
) -> PyResult<Query> {
    if !decorated(class)? {
        return Err(PyTypeError::new_err(format!(
            "`query` takes a node, or a class decorated with plexure.metadata, not {}",
            class.repr()?
        )));
    }
    let name: String = class.getattr("__name__")?.extract()?;
    if what.is_some() {
        return Err(PyTypeError::new_err(format!(
            "`query({name})` has nothing else to say: the table is the class"
        )));
    }
    let said = if all {
        format!("{name}, all=True")
    } else {
        name
    };
    Ok(Query {
        node: None,
        table: Some((class.clone().unbind(), all)),
        said,
    })
}

/// That the annotation of the input `input` of `node` fits the records of the
/// table `class`, which has `many` of them for the same values; `batch` if the
/// annotated images are known to be a batch.
#[expect(clippy::too_many_arguments)]
fn check_table_input(
    node: &str,
    input: &str,
    annotation: &Bound<'_, PyAny>,
    class: &Bound<'_, PyAny>,
    many: bool,
    batch: Option<bool>,
    all: bool,
    shaped: bool,
) -> PyResult<()> {
    let text = annotation_text(annotation)?;
    if text == DATAFRAME {
        return Ok(());
    }
    if is_dataframe(&text) {
        // The shape is a struct column, which only Polars is given.
        if shaped {
            return Err(PyTypeError::new_err(format!(
                "node `{node}`, input `{input}`: a table of metadata with a shape can only \
                 be a polars.DataFrame, not {text}"
            )));
        }
        return Ok(());
    }
    let model: String = class.getattr("__name__")?.extract()?;
    let why = if all {
        "with all=True it must be annotated polars.DataFrame".to_owned()
    } else if !many {
        // The record, or `None`.
        let typing = annotation.py().import("typing")?;
        let args = typing.call_method1("get_args", (annotation,))?;
        let none = annotation.py().get_type::<pyo3::types::PyNone>();
        let items = args.try_iter()?.collect::<PyResult<Vec<_>>>()?;
        let optional = items.len() == 2
            && items.iter().any(|a| a.is(class))
            && items.iter().any(|a| a.is(&none) || a.is_none());
        if optional && batch != Some(true) {
            return Ok(());
        }
        let found = annotation_text(annotation)?.replace("plexure.", "");
        match batch {
            Some(true) => format!(
                "the images are a batch, so it must be annotated polars.DataFrame, not {found}"
            ),
            _ => format!("it must be annotated {model} | None or polars.DataFrame, not {found}"),
        }
    } else {
        // `list[...]`, for a batch `list[list[...]]`, of the class itself.
        let typing = annotation.py().import("typing")?;
        let list = annotation.py().get_type::<PyList>();
        let depths: &[usize] = match batch {
            Some(true) => &[2],
            Some(false) => &[1],
            None => &[1, 2],
        };
        for &depth in depths {
            let mut inner = annotation.clone();
            let mut fits = true;
            for _ in 0..depth {
                let origin = typing.call_method1("get_origin", (&inner,))?;
                let args = typing.call_method1("get_args", (&inner,))?;
                if !origin.is(&list) || args.len()? != 1 {
                    fits = false;
                    break;
                }
                inner = args.get_item(0)?;
            }
            if fits && inner.is(class) {
                return Ok(());
            }
        }
        let expected = if batch == Some(true) {
            format!("list[list[{model}]]")
        } else {
            format!("list[{model}]")
        };
        let found = annotation_text(annotation)?.replace("plexure.", "");
        format!("it must be annotated {expected} or polars.DataFrame, not {found}")
    };
    Err(PyTypeError::new_err(format!(
        "node `{node}`, input `{input}`: {why}"
    )))
}

/// Whether `text` is a color shapes can be drawn in (used by `_shapes.py`).
#[pyfunction]
fn _is_color(text: &str) -> bool {
    plexure_core::parse_color(text).is_some()
}

/// The decorator returned by `plot(...)`.
#[pyclass(module = "plexure", frozen)]
struct PlotDecorator {
    settings: PlotSettings,
}

#[pymethods]
impl PlotDecorator {
    fn __call__(&self, target: &Bound<'_, PyAny>) -> PyResult<BoundFunction> {
        let mut function = BoundFunction::from_target(target, "plot")?;
        if function.plot.replace(self.settings).is_some() {
            return Err(PyValueError::new_err("`plot` is applied more than once"));
        }
        Ok(function)
    }
}

/// Sets how the plots the decorated node returns are drawn by default, e.g.
/// `@plot(interactive=False)`, `@plot(backend="svg")` or
/// `@plot(resolution=(800, 600))`. Apply it below
/// `@node()`.
#[pyfunction]
#[pyo3(signature = (*, backend=None, resolution=None, interactive=None))]
fn plot(
    backend: Option<&str>,
    resolution: Option<&Bound<'_, PyAny>>,
    interactive: Option<bool>,
) -> PyResult<PlotDecorator> {
    // A name, or a width and height.
    let mut name = None;
    let mut size = None;
    if let Some(resolution) = resolution {
        if let Ok(text) = resolution.extract::<String>() {
            name = Some(text);
        } else {
            size = Some(resolution.extract::<(i64, i64)>().map_err(|_| {
                PyTypeError::new_err("resolution must be `figure`, `area` or `(width, height)`")
            })?);
        }
    }
    let settings = PlotSettings::new(backend, name.as_deref(), size, interactive)
        .map_err(PyValueError::new_err)?;
    Ok(PlotDecorator { settings })
}

/// The decorator returned by `view()`.
#[pyclass(module = "plexure", frozen)]
struct ViewDecorator {
    plugin: PluginName,
}

#[pymethods]
impl ViewDecorator {
    fn __call__(&self, target: &Bound<'_, PyAny>) -> PyResult<BoundFunction> {
        let mut function = BoundFunction::from_target(target, "view")?;
        if function.plugin_view.replace(self.plugin).is_some() {
            return Err(PyValueError::new_err("`view` is applied more than once"));
        }
        Ok(function)
    }
}

/// Shows what the decorated node returns with a plugin (`"gstreamer"`), even if
/// its annotation does not say so. Apply it below `@node()`. The plugins have
/// decorators of their own, such as `plexure.ext.gstreamer.pipeline`.
#[pyfunction]
fn view(plugin: &str) -> PyResult<ViewDecorator> {
    let plugin = PluginName::new(plugin).ok_or_else(|| {
        PyValueError::new_err(format!("plugin `{plugin}` is not built into this plexure"))
    })?;
    Ok(ViewDecorator { plugin })
}

/// The plugin which claims results annotated like this, by its name.
#[pyfunction]
fn claimed_plugin(annotation: &str) -> Option<&'static str> {
    plexure_core::plugin::claimed(annotation).map(|(plugin, _)| plugin.name())
}

/// What `value`, given for input `name`, binds it to.
fn source_of(py: Python<'_>, name: &str, value: &Bound<'_, PyAny>) -> PyResult<Source> {
    Ok(if let Ok(node) = value.cast::<Node>() {
        Source::Node(node.clone().unbind())
    } else if let Ok(param) = value.cast::<Parameter>() {
        Source::Parameter(param.clone().unbind())
    } else if let Ok(query) = value.cast::<Query>() {
        let query = query.get();
        match (&query.node, &query.table) {
            (_, Some((class, all))) => Source::Table {
                class: class.clone_ref(py),
                all: *all,
            },
            (Some(node), None) => Source::Query {
                node: node.clone_ref(py),
                what: Queried::History,
            },
            (None, None) => unreachable!("a query is of a node or a table"),
        }
    } else if let Ok(conditional) = value.cast::<ConditionalSource>() {
        Source::Conditional(conditional.clone().unbind())
    } else if let Ok(setter) = value.cast::<Setter>() {
        Source::Setter(setter.get().target.clone_ref(py))
    } else if value.is_instance_of::<ToConnect>() {
        Source::Unconnected
    } else if let Ok(overridden) = value.cast::<Override>() {
        Source::Override(overridden.clone().unbind())
    } else {
        return Err(PyTypeError::new_err(format!(
            "input `{name}` can only be bound to a node, a Parameter, a query, \
             a setter, conditional(), override() or transform(), not {}",
            value.get_type().qualname()?
        )));
    })
}

/// What a `transform` takes the value of: refuses what it cannot.
fn transformed_source(py: Python<'_>, value: &Bound<'_, PyAny>) -> PyResult<Source> {
    let refused = |what: &str| {
        Err(PyTypeError::new_err(format!(
            "a transform cannot take {what}: its source is a node, a Parameter, override(), \
             query(node) or conditional()"
        )))
    };
    if value.is_instance_of::<Transform>() {
        return refused("another transform (compose them in one function)");
    }
    match source_of(py, "", value) {
        Ok(Source::Setter(_)) => refused("a setter"),
        Ok(Source::Unconnected) => refused("an Input(): transform what you connect to it"),
        // The annotation of the input says what the records are read into.
        Ok(Source::Table { .. }) => refused("the records of a table of metadata"),
        Ok(source) => Ok(source),
        Err(_) => refused(&value.repr()?.to_string()),
    }
}

/// A function applied to what an input is bound to, made by `plexure.transform`:
/// the input gets what it returns.
#[pyclass(module = "plexure", frozen)]
struct Transform {
    source: Py<PyAny>,
    function: Py<PyAny>,
    text: String,
}

#[pymethods]
impl Transform {
    #[new]
    fn new(source: &Bound<'_, PyAny>, function: &Bound<'_, PyAny>, text: String) -> PyResult<Self> {
        transformed_source(source.py(), source)?;
        if !function.is_callable() {
            return Err(PyTypeError::new_err(format!(
                "a transform needs a function, not {}",
                function.get_type().qualname()?
            )));
        }
        Ok(Self {
            source: source.clone().unbind(),
            function: function.clone().unbind(),
            text,
        })
    }

    /// What the graph says of the function.
    #[getter]
    fn text(&self) -> &str {
        &self.text
    }
}

/// A node computed with some parameters set otherwise, made by
/// `plexure.override`: the input gets its result as if those parameters had
/// the values given, whatever the user set.
#[pyclass(module = "plexure", frozen)]
struct Override {
    node: Py<Node>,
    /// By name, as `bind` takes them: of an explicit parameter its name, of an
    /// implicit one `node.input`.
    values: Vec<(String, Py<PyAny>)>,
}

#[pymethods]
impl Override {
    #[new]
    fn new(node: &Bound<'_, PyAny>, values: &Bound<'_, PyDict>) -> PyResult<Self> {
        let Ok(node) = node.cast::<Node>() else {
            return Err(PyTypeError::new_err(format!(
                "override() takes a node, not {}",
                node.get_type().qualname()?
            )));
        };
        if node.get().defines() {
            return Err(PyTypeError::new_err(format!(
                "override() takes a node computing a result: `{}` defines a parameter",
                node.get().name
            )));
        }
        let mut found = Vec::new();
        for (name, value) in values.iter() {
            found.push((name.extract::<String>()?, value.unbind()));
        }
        if found.is_empty() {
            return Err(PyTypeError::new_err(
                "override() needs at least one parameter to set",
            ));
        }
        Ok(Self {
            node: node.clone().unbind(),
            values: found,
        })
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let mut parts = vec![self.node.get().name.clone()];
        for (name, value) in &self.values {
            parts.push(format!("{name}={}", value.bind(py).repr()?));
        }
        Ok(format!("override({})", parts.join(", ")))
    }
}

/// `node`, computed as if the parameters named in `values` had those values,
/// to bind an input to: `@bind(exact=override(solve, method="exact"))`.
#[pyfunction(name = "override")]
#[pyo3(signature = (node, /, **values))]
fn override_values(
    node: &Bound<'_, PyAny>,
    values: Option<&Bound<'_, PyDict>>,
) -> PyResult<Override> {
    let empty = PyDict::new(node.py());
    Override::new(node, values.unwrap_or(&empty))
}

/// `value` as it would be entered for the parameter `key` of `graph`: the label
/// of the choice it is, or the text of a number, flag, string or path. `None` if
/// it is none of those.
fn entered_text(
    py: Python<'_>,
    g: &Global,
    graph: &plexure_core::Graph,
    key: ParamKey,
    value: &Bound<'_, PyAny>,
) -> PyResult<Option<String>> {
    let choices = match key {
        ParamKey::Explicit { parameter } => graph
            .parameter(parameter)
            .and_then(|p| p.choices.clone())
            .zip(g.parameter_values.get(parameter.0).and_then(Option::as_ref)),
        ParamKey::Implicit { node, input } => graph
            .node(node)
            .and_then(|n| n.inputs.get(input))
            .and_then(|i| i.choices.clone())
            .zip(
                g.input_values
                    .get(node.0)
                    .and_then(|v| v.get(input))
                    .and_then(Option::as_ref),
            ),
    };
    Ok(match choices {
        Some((choices, values)) => {
            let choice = Choice {
                choices,
                values: values.iter().map(|v| v.clone_ref(py)).collect(),
            };
            match choice.default_text(value)? {
                Some(text) => Some(text),
                // Its label will do.
                None => value
                    .extract::<String>()
                    .ok()
                    .filter(|label| choice.choices.options.contains(label)),
            }
        }
        None => default_text(graph.parameter_type(key), value),
    })
}

/// What an input bound with `override(source, ...)` overrides: the
/// parameters named in `values` (resolved among those `source` depends on,
/// with any choice of branches), with the text of each value.
fn resolve_overrides(
    py: Python<'_>,
    g: &Global,
    input: &str,
    source: NodeId,
    values: &[(String, Py<PyAny>)],
) -> PyResult<Vec<GraphOverride>> {
    let graph = g.graph.clone().build().map_err(graph_error)?.all_branches();
    let source_name = graph
        .node(source)
        .map_or("", |n| n.name.as_str())
        .to_owned();
    let depends = graph.parameter_set(source);
    let mut found = Vec::new();
    for (name, value) in values {
        let Some(&key) = depends.iter().find(|&&k| graph.parameter_label(k) == *name) else {
            let known: Vec<String> = depends.iter().map(|&k| graph.parameter_label(k)).collect();
            let known = match known.is_empty() {
                true => "it depends on none".to_owned(),
                false => format!("it depends on {}", known.join(", ")),
            };
            return Err(PyValueError::new_err(format!(
                "input `{input}` overrides `{name}`, which `{source_name}` does not depend on: \
                 {known}"
            )));
        };
        let value = value.bind(py);
        let text = entered_text(py, g, &graph, key, value)?;
        let Some(text) = text else {
            return Err(PyValueError::new_err(format!(
                "input `{input}` cannot set `{name}` to {}: it is of type `{}`",
                value.repr()?,
                graph.parameter_type(key)
            )));
        };
        found.push(GraphOverride { key, value: text });
    }
    found.sort();
    Ok(found)
}

/// The function of a [`Transform`], kept for the worker, and what it says.
struct Applied {
    function: Py<PyAny>,
    text: String,
}

impl Applied {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        Self {
            function: self.function.clone_ref(py),
            text: self.text.clone(),
        }
    }
}

/// What input `name` is bound to by `value`, and what `transform` applies to
/// what it is given.
fn bound_source(
    py: Python<'_>,
    name: &str,
    value: &Bound<'_, PyAny>,
) -> PyResult<(Source, Option<Applied>)> {
    let Ok(transform) = value.cast::<Transform>() else {
        return Ok((source_of(py, name, value)?, None));
    };
    let transform = transform.get();
    let applied = Applied {
        function: transform.function.clone_ref(py),
        text: transform.text.clone(),
    };
    let source = transformed_source(py, transform.source.bind(py))?;
    Ok((source, Some(applied)))
}

/// Binds inputs of the decorated function to other nodes or to explicit parameters:
/// `@bind(value=some_node, x=some_parameter)`. Apply it below `@node()`.
#[pyfunction]
#[pyo3(signature = (**bindings))]
fn bind(py: Python<'_>, bindings: Option<&Bound<'_, PyDict>>) -> PyResult<Bind> {
    let mut out = Vec::new();
    let mut transforms = Vec::new();
    for (name, value) in bindings.into_iter().flat_map(|d| d.iter()) {
        let name: String = name.extract()?;
        let (source, applied) = bound_source(py, &name, &value)?;
        transforms.extend(applied.map(|a| (name.clone(), a)));
        out.push((name, source));
    }
    if out.is_empty() {
        return Err(PyTypeError::new_err(
            "`bind` needs at least one input to bind",
        ));
    }
    Ok(Bind {
        bindings: out,
        transforms,
    })
}

/// The decorator returned by `node()`.
#[pyclass(module = "plexure", frozen)]
#[derive(Clone)]
struct NodeDecorator {
    browser: bool,
    worker: Option<String>,
    confirm: bool,
    lazy: bool,
    disable: bool,
    pure: bool,
    by_value: bool,
    storage: Storage,
}

#[pymethods]
impl NodeDecorator {
    fn __call__(&self, py: Python<'_>, target: &Bound<'_, PyAny>) -> PyResult<Node> {
        if target.is_instance_of::<Node>() {
            return Err(PyTypeError::new_err("this function is already a node"));
        }
        let bound = BoundFunction::from_target(target, "node")?;
        let func = bound.func.bind(py).clone();
        if !func.is_callable() {
            return Err(PyTypeError::new_err("`node` can only decorate a function"));
        }
        // Before registering, so that nothing is added if it is refused.
        if self.lazy && returns_parameter(&func)? {
            return Err(PyValueError::new_err(
                "a node returning a Parameter cannot have lazy=True",
            ));
        }
        if library::of_library(&func) {
            return library::declare(py, bound, self);
        }
        let name = func
            .getattr("__name__")
            .and_then(|n| n.extract())
            .unwrap_or_else(|_| "<callable>".into());
        let declared = library::declaration(py, bound, self)?;
        register(py, Arc::new(declared), name)
    }
}

/// Whether the return annotation of `func` is `Parameter[...]`, or that or `None`.
fn returns_parameter(func: &Bound<'_, PyAny>) -> PyResult<bool> {
    let py = func.py();
    let kwargs = PyDict::new(py);
    kwargs.set_item("eval_str", true)?;
    let inspect = py.import("inspect")?;
    let signature = inspect.call_method("signature", (func,), Some(&kwargs))?;
    let returns = signature.getattr("return_annotation")?;
    let (returns, _) = without_none(&returns)?;
    let origin = py
        .import("typing")?
        .call_method1("get_origin", (returns,))?;
    Ok(origin.is(py.get_type::<Parameter>()))
}

/// `annotation` without `None`, if it is a union of one type with it (`T | None`,
/// `Optional[T]`), and whether it was; else `annotation` itself.
fn without_none<'py>(annotation: &Bound<'py, PyAny>) -> PyResult<(Bound<'py, PyAny>, bool)> {
    let py = annotation.py();
    if !allows_none(annotation)? || annotation.is_none() {
        return Ok((annotation.clone(), false));
    }
    let typing = py.import("typing")?;
    let none_type = py.None().bind(py).get_type();
    let args = typing.call_method1("get_args", (annotation,))?;
    let mut others = Vec::new();
    for arg in args.try_iter()? {
        let arg = arg?;
        if !arg.is(&none_type) {
            others.push(arg);
        }
    }
    match <[_; 1]>::try_from(others) {
        Ok([only]) => Ok((only, true)),
        Err(_) => Ok((annotation.clone(), false)),
    }
}

/// What shows results annotated like this, if they are seen in a tab of their
/// own: `stored_as` is theirs, `image` says that there is an `@image`.
fn view_kind(
    annotation: &Bound<'_, PyAny>,
    stored_as: Option<ResultKind>,
    image: bool,
) -> PyResult<Option<ViewKind>> {
    match stored_as {
        Some(ResultKind::Frame) => return Ok(Some(ViewKind::Table)),
        Some(ResultKind::Picture) => return Ok(Some(ViewKind::Image)),
        Some(ResultKind::Structured) => return Ok(Some(ViewKind::Value)),
        // Without `@image` an array is a grid of numbers.
        Some(ResultKind::Array) if !image => return Ok(Some(ViewKind::Table)),
        Some(ResultKind::Array) | None => {}
    }
    if image || annotation_text(annotation)? == PLEXURE_IMAGE {
        return Ok(Some(ViewKind::Image));
    }
    if let Some((plugin, claim)) = plexure_core::plugin::claimed(&annotation_text(annotation)?) {
        if claim.plot {
            return Ok(Some(ViewKind::Plot));
        }
        let name = PluginName::new(plugin.name()).expect("registered");
        return Ok(Some(ViewKind::Plugin(name)));
    }
    // Without having been imported there are no figures.
    let modules = annotation.py().import("sys")?.getattr("modules")?;
    for (module, class) in [
        ("matplotlib.figure", "Figure"),
        ("plotnine", "ggplot"),
        ("plotnine.composition", "Compose"),
    ] {
        let module = modules.call_method1("get", (module,))?;
        if module.is_none() {
            continue;
        }
        if let Ok(annotation) = annotation.cast::<PyType>()
            && annotation.is_subclass(&module.getattr(class)?)?
        {
            return Ok(Some(ViewKind::Plot));
        }
    }
    Ok(None)
}

/// How the results of a node are to be shown, and what selecting in them sets.
struct Decorations<'a> {
    /// What is applied to what inputs are given, by input.
    transforms: Vec<(&'a str, &'a Applied)>,
    select: Vec<(&'a str, &'a Target)>,
    image: Option<&'a ImageUse>,
    plot: Option<PlotSettings>,
    plugin_view: Option<PluginName>,
}

/// The inputs of a signature, not bound, whose annotation is `plexure.SetProgress`,
/// `plexure.ShouldStop`, `plexure.Run` or `plexure.Parameters`, with what they are bound to.
fn given_by_annotation(
    py: Python<'_>,
    signature: &Bound<'_, PyAny>,
    bindings: &[(&str, &Source)],
) -> PyResult<Vec<(String, Source)>> {
    let types = py.import("plexure._types")?;
    let progress = types.getattr("SetProgress")?;
    let stop = types.getattr("ShouldStop")?;
    let run = types.getattr("Run")?;
    let parameters = types.getattr("Parameters")?;
    let mut out = Vec::new();
    for item in signature
        .getattr("parameters")?
        .call_method0("items")?
        .try_iter()?
    {
        let (name, param): (String, Bound<'_, PyAny>) = item?.extract()?;
        if bindings.iter().any(|(n, _)| *n == name) {
            continue;
        }
        let annotation = param.getattr("annotation")?;
        let source = if annotation.is(&progress) {
            Source::Progress
        } else if annotation.is(&stop) {
            Source::Cancel
        } else if annotation.is(&run) {
            Source::Run
        } else if annotation.is(&parameters) {
            Source::Parameters
        } else {
            continue;
        };
        out.push((name, source));
    }
    Ok(out)
}

/// Inspects the function of `declared` and adds it to the global graph as the
/// node `name`.
fn register(py: Python<'_>, declared: Arc<Declaration>, name: String) -> PyResult<Node> {
    let bound = &declared.bound;
    let settings = &declared.settings;
    // What a node of a library refers to is made before it.
    let refers = library::references(py, bound)?;
    let made = |node: &Py<Node>| declared.made.iter().find(|(from, _)| from.is(node));
    if let Some(node) = refers
        .iter()
        .find(|n| n.get().library && made(n).is_none())
    {
        return Err(library::refuse_library(&node.get().name));
    }
    let func = bound.func.bind(py);
    let bindings: Vec<(&str, &Source)> =
        (bound.bindings.iter().map(|(n, s)| (n.as_str(), s))).collect();
    let bindings = bindings.as_slice();
    let decorations = Decorations {
        transforms: (bound.transforms.iter().map(|(n, a)| (n.as_str(), a))).collect(),
        select: bound.select.iter().map(|(n, t)| (n.as_str(), t)).collect(),
        image: bound.image.as_ref(),
        plot: bound.plot,
        plugin_view: bound.plugin_view,
    };
    let browser = settings.browser;
    let storage = &settings.storage;
    let doc: Option<String> = func.getattr("__doc__").ok().and_then(|d| d.extract().ok());
    let doc = doc.as_deref().and_then(plexure_core::doc::clean);

    let inspect = py.import("inspect")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("eval_str", true)?;
    let signature = inspect.call_method("signature", (func,), Some(&kwargs))?;
    let empty = inspect.getattr("Parameter")?.getattr("empty")?;
    let kind_var_positional = inspect.getattr("Parameter")?.getattr("VAR_POSITIONAL")?;
    let kind_var_keyword = inspect.getattr("Parameter")?.getattr("VAR_KEYWORD")?;

    // Inputs which an annotation alone binds: the functions of a run, which
    // nothing else could fill.
    let injected = given_by_annotation(py, &signature, bindings)?;
    let bindings: Vec<(&str, &Source)> = bindings
        .iter()
        .copied()
        .chain(injected.iter().map(|(n, s)| (n.as_str(), s)))
        .collect();
    let bindings = bindings.as_slice();

    // The tables of metadata the node edits or queries.
    let mut infos: Vec<TableInfo> = Vec::new();
    let used = bindings.iter().filter_map(|(_, source)| match source {
        Source::Table { class, .. } => Some(class),
        _ => None,
    });
    let edited = decorations
        .image
        .into_iter()
        .flat_map(|image| &image.tables);
    for class in used.chain(edited) {
        if !infos
            .iter()
            .any(|info| info.class.bind(py).is(class.bind(py)))
        {
            let mut info = TableInfo::of(class.bind(py))?;
            for key in &mut info.keys {
                if let Target::Node(node) = key
                    && let Some((_, instance)) = made(node)
                {
                    *node = instance.clone_ref(py);
                }
            }
            infos.push(info);
        }
    }
    let info_of = |class: &Py<PyAny>| infos.iter().find(|i| i.class.bind(py).is(class.bind(py)));

    let mut inputs = Vec::new();
    for (pname, param) in signature
        .getattr("parameters")?
        .call_method0("items")?
        .try_iter()?
        .map(|i| {
            i.and_then(|i| {
                let (n, p): (String, Bound<'_, PyAny>) = i.extract()?;
                Ok((n, p))
            })
        })
        .collect::<PyResult<Vec<_>>>()?
    {
        let kind = param.getattr("kind")?;
        if kind.eq(&kind_var_positional)? || kind.eq(&kind_var_keyword)? {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: variadic parameter `{pname}` is not supported"
            )));
        }
        let annotation = param.getattr("annotation")?;
        if annotation.is(&empty) {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: parameter `{pname}` needs a type annotation"
            )));
        }
        let ty = annotation_text(&annotation)?;
        if let Some((_, Source::Table { class, all })) = bindings.iter().find(|(n, _)| *n == pname)
            && let Some(info) = info_of(class)
        {
            // Whether the images are a batch, if that is known: of the nodes
            // which edit the table, this one among them.
            let editing = decorations
                .image
                .is_some_and(|image| image.tables.iter().any(|t| t.bind(py).is(class.bind(py))));
            let here = decorations
                .image
                .and_then(|image| image.spec.as_ref())
                .map(|spec| spec.batch.is_some());
            let g = global();
            let position = g
                .tables
                .iter()
                .position(|t| t.class.bind(py).is(class.bind(py)));
            let elsewhere = position.map(|i| g.graph.table_is_batch(MetadataId(i)));
            drop(g);
            let batch = if editing { here } else { elsewhere };
            check_table_input(
                &name,
                &pname,
                &annotation,
                class.bind(py),
                info.many,
                batch,
                *all,
                info.python.shape.is_some(),
            )?;
        }
        let bound = bindings.iter().find(|(n, _)| *n == pname).map(|(_, s)| *s);
        // What the type of the parameter it is bound to is, if it is bound to
        // one: that says what can be chosen.
        let parameter = match bound {
            Some(Source::Parameter(p)) => {
                let p = p.get();
                let choice = p.choice.as_ref().map(|c| Choice {
                    choices: c.choices.clone(),
                    values: c.clone_values(py),
                });
                Some((p.ty.clone(), choice))
            }
            Some(Source::Node(n)) => n.get().parameter.and_then(|id| defined(py, n.get(), id)),
            _ => None,
        };
        // Whether a node feeds it, and else whether a value can be given.
        let from_node = parameter.is_none()
            && matches!(
                bound,
                Some(
                    Source::Node(_)
                        | Source::Override(_)
                        | Source::Query { .. }
                        | Source::Table { .. }
                        | Source::Setter(_)
                        | Source::Progress
                        | Source::Cancel
                        | Source::Run
                        | Source::Parameters
                        | Source::Unconnected
                        | Source::Conditional(_)
                )
            );
        // The worker translates what a setter is given by the values of its
        // parameter.
        let set = match bound {
            Some(Source::Setter(target)) => Some(target.choice(py)),
            _ => None,
        };
        // Functions of Plexure's, whatever the annotation says.
        let given = matches!(
            bound,
            Some(Source::Progress | Source::Cancel | Source::Run | Source::Parameters)
        );
        // What the user chooses from, if the input chooses its branch itself.
        let selector = match bound {
            Some(Source::Conditional(c)) => Some(c.get().selector(py)),
            _ => None,
        };
        let conditional_input = selector.is_some();
        let (fed, choice) = match parameter {
            Some((fed, choice)) => (Some(fed), choice),
            None => match set {
                Some(choice) => (None, choice),
                None if given => (None, None),
                None => match selector {
                    Some(selector) => (None, selector),
                    None => (None, Choice::of(&annotation)?),
                },
            },
        };
        let fillable =
            choice.is_some() || ValueType::from_annotation(fed.as_deref().unwrap_or(&ty)).is_some();
        let default = param.getattr("default")?;
        let default = if default.is(&empty) {
            None
        } else {
            // What is chosen from is not what the function has a default of.
            let text = match &choice {
                Some(choice) if !conditional_input => choice.default_text(&default)?,
                _ => default_text(&ty, &default),
            };
            let repr = if from_node || fillable {
                None
            } else {
                // One that cannot even be written cannot be compared.
                stable_repr(&default).unwrap_or(None)
            };
            Some(DefaultValue { text, repr })
        };
        // Without a function: whether an input may be given nothing.
        let optional = !param.getattr("default")?.is(&empty) || allows_none(&annotation)?;
        if let Some(Source::Conditional(c)) = bound
            && c.get().gaps
            && !optional
        {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: some values of the condition of `{pname}` choose no source, \
                 so it needs a default, or an annotation which allows None"
            )));
        }
        // What a node may leave unused (`-> Parameter[T] | None`) gives nothing
        // then, as a conditional which chooses nothing.
        let unused_by = match bound {
            Some(Source::Node(n)) => may_be_unused(n.get()).then_some(n),
            Some(Source::Conditional(c)) => {
                let c = c.get();
                if let Some(Condition::Target(Target::Node(n))) = &c.condition
                    && may_be_unused(n.get())
                {
                    return Err(PyTypeError::new_err(format!(
                        "node `{name}`: `{pname}` cannot be decided by `{}`, which may return \
                         None: a condition needs a value",
                        n.get().name
                    )));
                }
                c.branches.iter().find_map(|(_, branch)| match branch {
                    BranchOf::Parameter(Target::Node(n)) if may_be_unused(n.get()) => Some(n),
                    _ => None,
                })
            }
            _ => None,
        };
        if let Some(n) = unused_by
            && !optional
        {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: `{pname}` is bound to `{}`, which may return None, so it needs \
                 a default, or an annotation which allows None",
                n.get().name
            )));
        }
        inputs.push((pname, ty, default, choice, optional));
    }
    let mut returns = signature.getattr("return_annotation")?;
    if returns.is(&inspect.getattr("Signature")?.getattr("empty")?) {
        // An action, confirmed and run, has nothing to say of what it returns.
        if !settings.confirm {
            return Err(PyTypeError::new_err(format!(
                "node `{name}` needs a return type annotation (only a `confirm=True` node \
                 may have none, which means None)"
            )));
        }
        returns = py.None().into_bound(py);
    }
    let defines = returned_parameter(&name, &returns)?;
    if defines.is_some() {
        let refused = |why: &str| {
            Err(PyValueError::new_err(format!(
                "node `{name}`: a node returning a Parameter {why}"
            )))
        };
        if browser {
            return refused("cannot have browser=True");
        }
        if storage.persist {
            return refused("cannot have persist");
        }
        if settings.by_value {
            return refused(
                "cannot have tracked_by=\"value\": what takes the parameter goes by its value already",
            );
        }
        if decorations.image.is_some() || decorations.plot.is_some() {
            return refused("cannot have `image` or `plot`");
        }
    }
    let choice = Choice::of(&returns)?.is_some();
    let displayable = defines.is_some() || choice || is_tree(&returns)?;
    // Choices can be tuples, but are single values.
    let stored_as = if choice { None } else { stored_as(&returns)? };
    let spec = decorations.image.and_then(|image| image.spec.as_ref());
    let view = if let Some(plugin) = decorations.plugin_view {
        if decorations.image.is_some() || decorations.plot.is_some() || defines.is_some() {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: `view` cannot go with `image`, `plot` or a returned Parameter"
            )));
        }
        if browser {
            return Err(PyValueError::new_err(format!(
                "node `{name}`: browsers have no plugins for `view`"
            )));
        }
        Some(ViewKind::Plugin(plugin))
    } else {
        view_kind(&returns, stored_as, spec.is_some())?
    };
    let decider = match &defines {
        Some(_) => None,
        None => decider_of(&returns)?,
    };
    let returns = match &defines {
        Some(Defines { ty, optional, .. }) => match optional {
            true => format!("Parameter[{ty}] | None"),
            false => format!("Parameter[{ty}]"),
        },
        None => annotation_text(&returns)?,
    };
    if !decorations.select.is_empty() {
        let frames = matches!(stored_as, Some(ResultKind::Frame | ResultKind::Structured));
        // Else it applies to the table of stored results.
        let stored = storage.persist && ValueType::from_annotation(&returns).is_some();
        if !frames && !stored {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: `select` needs a return annotation of a data frame or of a \
                 structured value, or `persist` and float, int, bool, str or pathlib.Path, not {returns}"
            )));
        }
    }
    let setters: Vec<(&str, &Target)> = bindings
        .iter()
        .filter_map(|&(input, source)| match source {
            Source::Setter(target) => Some((input, target)),
            _ => None,
        })
        .collect();
    if !setters.is_empty() {
        let refused = |why: &str| {
            Err(PyValueError::new_err(format!(
                "node `{name}`: a node with a setter {why}"
            )))
        };
        if storage.persist {
            return refused("cannot have persist: callbacks cannot be stored");
        }
        if decorations.plot.is_some_and(|plot| !plot.interactive) {
            return refused("needs interactive plots: nothing can be selected in a picture");
        }
    }
    if settings.by_value
        && !choice
        && stored_as.is_none()
        && ValueType::from_annotation(&returns).is_none()
    {
        return Err(PyTypeError::new_err(format!(
            "node `{name}`: tracked_by=\"value\" needs a return annotation of a type whose \
             values can be compared (float, int, bool, str, an enum, a data frame, an \
             array, an image or a dict, list, tuple or pydantic model), not {returns}"
        )));
    }
    if storage.persist {
        if settings.confirm && returns == "None" {
            return Err(PyValueError::new_err(format!(
                "node `{name}`: a `confirm=True` node returning None cannot have persist: \
                 it has no result to store"
            )));
        }
        let image = spec.is_some();
        check_mode(&returns, stored_as, image, storage.persist_mode)
            .map_err(|e| PyValueError::new_err(format!("node `{name}`: {e}")))?;
    }

    for (bound_name, _) in bindings {
        if !inputs.iter().any(|(n, ..)| n == bound_name) {
            return Err(PyTypeError::new_err(format!(
                "node `{name}` has no parameter `{bound_name}` to bind"
            )));
        }
    }

    let func = func.clone().unbind();
    let mut g = global();
    let epoch = g.epoch;
    let mut staged = Staged::new(&g);
    // The tables which are not in the graph yet come with the node.
    let mut new_tables: Vec<Metadata> = Vec::new();
    let mut new_classes: Vec<LayerClass> = Vec::new();
    let mut table_ids: Vec<MetadataId> = Vec::new();
    for info in &infos {
        let existing = g
            .tables
            .iter()
            .position(|t| t.class.bind(py).is(info.class.bind(py)));
        if let Some(position) = existing {
            table_ids.push(MetadataId(position));
            continue;
        }
        let mut keys = Vec::new();
        for key in &info.keys {
            if key.epoch() != epoch {
                return Err(PyValueError::new_err(format!(
                    "the metadata {} is kept by a parameter from before `clear_graph()` was called",
                    info.name
                )));
            }
            // A node returning a parameter has made it already.
            keys.extend(staged.target(py, key));
        }
        table_ids.push(MetadataId(g.graph.metadata.len() + new_tables.len()));
        let mut table = Metadata::new(info.name.clone(), keys, info.many);
        table.region.clone_from(&info.region);
        table.fields.clone_from(&info.fields);
        new_tables.push(table);
        new_classes.push(info.python.clone_ref(py));
    }
    let table_id = |class: &Py<PyAny>| {
        let at = infos
            .iter()
            .position(|i| i.class.bind(py).is(class.bind(py)));
        at.and_then(|at| table_ids.get(at).copied())
    };
    let mut graph_inputs = Vec::new();
    let mut input_values = Vec::new();
    let mut input_transforms = Vec::new();
    for (iname, ty, default, choice, optional) in inputs {
        let (choices, values) = choice.map(|c| (c.choices, c.values)).unzip();
        // The constants of a conditional binding, whatever chooses.
        let values = match bindings.iter().find(|(n, _)| *n == iname) {
            Some((_, Source::Conditional(c))) if values.is_none() => {
                let c = c.get();
                let constant = c
                    .branches
                    .iter()
                    .any(|(_, b)| matches!(b, BranchOf::Constant));
                constant.then(|| c.values.iter().map(|v| v.clone_ref(py)).collect())
            }
            _ => values,
        };
        input_values.push(values);
        let mut overrides = Vec::new();
        let binding = match bindings.iter().find(|(n, _)| *n == iname) {
            None => Binding::Implicit,
            Some((_, Source::Node(n))) => {
                let n = n.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                match n.parameter {
                    Some(parameter) => Binding::Parameter { parameter },
                    None => Binding::Node { node: n.id },
                }
            }
            Some((_, Source::Override(o))) => {
                let n = o.get().node.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                overrides = resolve_overrides(py, &g, &iname, n.id, &o.get().values)?;
                Binding::Node { node: n.id }
            }
            Some((_, Source::Query { node, what })) => {
                let n = node.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                let found = g.graph.node(n.id);
                let has_history = found.is_some_and(|f| {
                    f.storage.persist && ValueType::from_annotation(&f.returns).is_some()
                });
                if !has_history {
                    return Err(PyValueError::new_err(format!(
                        "`query({})`: only nodes with `persist` returning float, int, bool, \
                         str or pathlib.Path have a history",
                        n.name
                    )));
                }
                Binding::Query {
                    node: n.id,
                    what: *what,
                }
            }
            Some((_, Source::Table { class, all })) => match table_id(class) {
                Some(table) => Binding::Table { table, all: *all },
                None => return Err(stale(&iname)),
            },
            // Bound below, after the other parameters.
            Some((_, Source::Setter(target))) => {
                if target.epoch() != epoch {
                    return Err(stale(&iname));
                }
                Binding::Implicit
            }
            Some((_, Source::Progress)) => Binding::Progress,
            Some((_, Source::Cancel)) => Binding::Cancel,
            Some((_, Source::Run)) => Binding::Run,
            Some((_, Source::Parameters)) => Binding::Parameters,
            Some((_, Source::Unconnected)) => Binding::Unconnected,
            Some((_, Source::Conditional(c))) => {
                let c = c.get();
                let (condition, by_node) = match &c.condition {
                    Some(Condition::Target(target)) => {
                        if target.epoch() != epoch {
                            return Err(stale(&iname));
                        }
                        (staged.target(py, target), None)
                    }
                    Some(Condition::Result(node)) => {
                        let node = node.get();
                        if node.epoch != epoch {
                            return Err(stale(&iname));
                        }
                        if let Some(Some(decider)) = g.deciders.get_mut(node.id.0) {
                            decider.used = true;
                        }
                        (None, Some(node.id))
                    }
                    None => (None, None),
                };
                let mut branches = Vec::new();
                for (label, branch) in &c.branches {
                    let source = match branch {
                        BranchOf::Node(n) => {
                            let n = n.get();
                            if n.epoch != epoch {
                                return Err(stale(&iname));
                            }
                            BranchSource::Node { node: n.id }
                        }
                        BranchOf::Parameter(target) => {
                            if target.epoch() != epoch {
                                return Err(stale(&iname));
                            }
                            match staged.target(py, target) {
                                Some(parameter) => BranchSource::Parameter { parameter },
                                None => return Err(stale(&iname)),
                            }
                        }
                        BranchOf::Constant => BranchSource::Constant,
                    };
                    branches.push(GraphBranch {
                        label: label.clone(),
                        source,
                    });
                }
                Binding::Conditional(GraphConditional {
                    condition,
                    by_node,
                    branches,
                    optional,
                    chosen: None,
                })
            }
            Some((_, Source::Parameter(p))) => {
                let p = p.get();
                if p.epoch != epoch {
                    return Err(stale(&iname));
                }
                Binding::Parameter {
                    parameter: staged.parameter(py, p),
                }
            }
        };
        let applied = decorations
            .transforms
            .iter()
            .find(|(n, _)| *n == iname)
            .map(|(_, applied)| *applied);
        input_transforms.push(applied.map(|a| a.function.clone_ref(py)));
        graph_inputs.push(Input {
            name: iname,
            ty,
            binding,
            default,
            choices,
            transform: applied.map(|a| GraphTransform {
                text: a.text.clone(),
            }),
            overrides,
        });
    }
    for (input, target) in &setters {
        let parameter = staged.target(py, target);
        let found = graph_inputs.iter_mut().find(|i| i.name == *input);
        if let (Some(input), Some(parameter)) = (found, parameter) {
            input.binding = Binding::Setter { parameter };
        }
    }
    let mut node = GraphNode::new(name.clone(), graph_inputs, returns);
    node.id = g.graph.next_node();
    node.doc = doc;
    node.browser = browser;
    node.worker = settings.worker.clone();
    node.confirm = settings.confirm;
    node.lazy = settings.lazy;
    node.disabled = settings.disable;
    node.impure = !settings.pure;
    node.by_value = settings.by_value;
    node.storage = storage.clone();
    node.stored_as = stored_as;
    node.image = spec.cloned();
    node.plot = decorations.plot;
    node.displayable = displayable;
    node.view = view;
    let selected = decorations.select.iter().copied();
    for (column, target) in selected {
        if target.epoch() != epoch {
            return Err(stale(column));
        }
        let parameter = staged.target(py, target);
        node.select.extend(parameter.map(|parameter| Selector {
            column: column.to_owned(),
            parameter,
        }));
    }
    let overlay_of = decorations.image.map_or(&[][..], |image| &image.overlays);
    for overlay in overlay_of {
        let overlay = overlay.get();
        if overlay.epoch != epoch {
            return Err(stale("overlay"));
        }
        node.overlays.push(overlay.id);
    }
    if let Some(image) = decorations.image.filter(|image| !image.tables.is_empty()) {
        if !browser && view != Some(ViewKind::Image) {
            return Err(PyValueError::new_err(format!(
                "node `{name}`: `annotate` needs a node returning images"
            )));
        }
        let tables = image.tables.iter().filter_map(table_id).collect();
        node.annotate = Some(AnnotateSpec { tables });
    }
    let parameter = defines.map(|defines| {
        let Defines {
            ty,
            choice,
            optional,
        } = defines;
        let mut parameter = GraphParameter::new(ty, Some(name.clone()));
        parameter.source = Some(node.id);
        parameter.optional = optional;
        parameter.choices = choice.as_ref().map(|c| c.choices.clone());
        staged.push(parameter, choice.map(|c| c.values))
    });
    // All of it, or nothing if it is refused.
    let id = g
        .graph
        .try_add(std::mem::take(&mut staged.parameters), new_tables, node)
        .map_err(graph_error)?;
    staged.commit(&mut g);
    g.tables.extend(new_classes);
    g.functions.push(func.clone_ref(py));
    g.deciders.push(decider);
    g.input_values.push(input_values);
    g.input_transforms.push(input_transforms);
    Ok(Node {
        id,
        epoch,
        func,
        name,
        parameter,
        declared: declared.clone(),
        library: false,
    })
}

/// What a node annotated to return `returns` offers a conditional binding to be
/// decided by: a `bool`, `int`, `str`, an enum (not flags) or a `Literal`.
fn decider_of(returns: &Bound<'_, PyAny>) -> PyResult<Option<Decider>> {
    let choice = Choice::of(returns)?;
    if choice.as_ref().is_some_and(|c| c.choices.multiple) {
        return Ok(None);
    }
    let ty = annotation_text(returns)?;
    let plain = matches!(ty.as_str(), "bool" | "int" | "str");
    Ok((choice.is_some() || plain).then_some(Decider {
        ty,
        choice,
        used: false,
    }))
}

/// Whether `annotation` allows `None`: it is `None`, or a union with it.
fn allows_none(annotation: &Bound<'_, PyAny>) -> PyResult<bool> {
    let py = annotation.py();
    if annotation.is_none() {
        return Ok(true);
    }
    let typing = py.import("typing")?;
    let origin = typing.call_method1("get_origin", (annotation,))?;
    let union = origin.is(&typing.getattr("Union")?)
        || origin.is(&py.import("types")?.getattr("UnionType")?);
    if !union {
        return Ok(false);
    }
    let none_type = py.None().bind(py).get_type();
    for arg in typing.call_method1("get_args", (annotation,))?.try_iter()? {
        if arg?.is(&none_type) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Whether `node` defines a parameter and may return `None` for it
/// (`-> Parameter[T] | None`), which leaves the parameter unused.
fn may_be_unused(node: &Node) -> bool {
    let g = global();
    // From before `clear_graph`: reported when binding to it.
    node.epoch == g.epoch
        && node
            .parameter
            .and_then(|p| g.graph.parameter(p))
            .is_some_and(|p| p.optional)
}

/// The type of the parameter `node` defines, and what can be chosen for it.
fn defined(py: Python<'_>, node: &Node, parameter: ParamId) -> Option<(String, Option<Choice>)> {
    let g = global();
    // From before `clear_graph`: reported when binding to it.
    if node.epoch != g.epoch {
        return None;
    }
    let found = g.graph.parameter(parameter)?;
    let values = g.parameter_values.get(parameter.0)?.as_ref();
    let choice = found
        .choices
        .clone()
        .zip(values)
        .map(|(choices, values)| Choice {
            choices,
            values: values.iter().map(|v| v.clone_ref(py)).collect(),
        });
    Some((found.ty.clone(), choice))
}

/// What a node defining a parameter says of it by its return annotation.
struct Defines {
    /// `T` of `Parameter[T]`, as text.
    ty: String,
    /// What can be chosen for it.
    choice: Option<Choice>,
    /// `Parameter[T] | None`: the node may say that it is not used.
    optional: bool,
}

/// For a return annotation of `Parameter[T]` or `Parameter[T] | None` (also
/// written `Optional[Parameter[T]]`): what it says. `None` for other annotations.
fn returned_parameter(node: &str, returns: &Bound<'_, PyAny>) -> PyResult<Option<Defines>> {
    let (returns, optional) = without_none(returns)?;
    let returns = &returns;
    let py = returns.py();
    let typing = py.import("typing")?;
    let class = py.get_type::<Parameter>();
    let refused = || {
        Err(PyTypeError::new_err(format!(
            "node `{node}`: to return a parameter, annotate it with Parameter[T], T being \
             float, int, bool, str, pathlib.Path, an enum, a flag or a Literal"
        )))
    };
    if returns.is(&class) {
        return refused();
    }
    if !typing.call_method1("get_origin", (returns,))?.is(&class) {
        return Ok(None);
    }
    let args = typing.call_method1("get_args", (returns,))?;
    let args = args.cast::<PyTuple>()?;
    if args.len() != 1 {
        return refused();
    }
    let ty = args.get_item(0)?;
    let choice = Choice::of(&ty)?;
    let ty = annotation_text(&ty)?;
    if choice.is_none() && ValueType::from_annotation(&ty).is_none() {
        return refused();
    }
    Ok(Some(Defines {
        ty,
        choice,
        optional,
    }))
}

fn stale(input: &str) -> PyErr {
    PyValueError::new_err(format!(
        "input `{input}` is bound to an object from before `clear_graph()` was called"
    ))
}

/// The `cache_size` argument of `node`: an `int` of at least 1, or `None`.
fn cache_size(size: Option<&Bound<'_, PyAny>>) -> PyResult<Option<usize>> {
    let Some(size) = size else {
        return Ok(None);
    };
    if !size.is_instance_of::<PyInt>() || size.is_instance_of::<PyBool>() {
        return Err(PyTypeError::new_err(format!(
            "cache_size must be an int or None, not {}",
            size.get_type().qualname()?
        )));
    }
    if size.lt(1)? {
        return Err(PyValueError::new_err("cache_size must be at least 1"));
    }
    // More than there can be is no limit.
    Ok(Some(size.extract().unwrap_or(usize::MAX)))
}

/// A default written such that the same value always is: for `None`, `bool`,
/// `int`, `float`, `str`, `bytes`, enum members and tuples of these. Other values
/// may look different every time.
fn stable_repr(value: &Bound<'_, PyAny>) -> PyResult<Option<String>> {
    let plain = value.is_none()
        || value.is_exact_instance_of::<PyBool>()
        || value.is_exact_instance_of::<PyInt>()
        || value.is_exact_instance_of::<PyFloat>()
        || value.is_exact_instance_of::<PyString>()
        || value.is_exact_instance_of::<PyBytes>();
    if plain {
        return value.repr()?.extract().map(Some);
    }
    let enum_class = value.py().import("enum")?.getattr("Enum")?;
    if value.is_instance(&enum_class)? {
        let class: String = value.get_type().qualname()?.extract()?;
        let name: Option<String> = value.getattr("name")?.extract()?;
        // A combination of no flags has no name.
        return Ok(Some(match name {
            Some(name) => format!("{class}.{name}"),
            None => format!("{class}({})", value.getattr("value")?.repr()?),
        }));
    }
    let Ok(tuple) = value.cast_exact::<PyTuple>() else {
        return Ok(None);
    };
    let mut parts = Vec::new();
    for part in tuple {
        let Some(part) = stable_repr(&part)? else {
            return Ok(None);
        };
        parts.push(part);
    }
    Ok(Some(format!("({},)", parts.join(", "))))
}

/// Decorator that turns a function into a node of the global compute graph. With
/// `browser=True` the web UI computes it in the browser. With `cache=True` every
/// result (or the `cache_size` last used) is kept in memory, and with `persist` every
/// result is kept in a database, for which the `version` is needed.
#[pyfunction]
#[pyo3(signature = (*, browser=false, cache=false, cache_size=None, persist=None, version=None, confirm=false, lazy=false, worker=None, disable=false, pure=true, tracked_by="inputs"))]
#[allow(clippy::too_many_arguments)]
fn node(
    browser: bool,
    cache: bool,
    cache_size: Option<&Bound<'_, PyAny>>,
    persist: Option<&Bound<'_, PyAny>>,
    version: Option<String>,
    confirm: bool,
    lazy: bool,
    worker: Option<String>,
    disable: bool,
    pure: bool,
    tracked_by: &str,
) -> PyResult<NodeDecorator> {
    let by_value = match tracked_by {
        "inputs" => false,
        "value" => true,
        other => {
            return Err(PyValueError::new_err(format!(
                "tracked_by is \"inputs\" or \"value\", not {other:?}"
            )));
        }
    };
    if let Some(name) = &worker {
        if name.trim().is_empty() {
            return Err(PyValueError::new_err(
                "the name of a `worker` cannot be empty",
            ));
        }
        if browser {
            return Err(PyValueError::new_err(
                "`worker` cannot be used with browser=True",
            ));
        }
    }
    let persist_mode = persist_mode(persist)?;
    let persist = persist_mode.is_some();
    if version.as_deref() == Some("") {
        return Err(PyValueError::new_err("version must not be empty"));
    }
    if persist && version.is_none() {
        return Err(PyValueError::new_err("persist needs a version, such as version=\"auto\""));
    }
    if persist && browser {
        return Err(PyValueError::new_err(
            "persist cannot be used with browser=True",
        ));
    }
    if persist && !pure {
        return Err(PyValueError::new_err(
            "persist cannot be used with pure=False: what such a node returns is not to be kept",
        ));
    }
    let cache_size = self::cache_size(cache_size)?;
    if cache_size.is_some() && !cache {
        return Err(PyValueError::new_err("cache_size needs cache=True"));
    }
    let storage = Storage {
        cache,
        cache_size,
        persist,
        persist_mode: persist_mode.unwrap_or_default(),
        version,
    };
    Ok(NodeDecorator {
        browser,
        worker,
        confirm,
        lazy,
        disable,
        pure,
        by_value,
        storage,
    })
}

/// The global compute graph as a JSON document.
#[pyfunction]
fn graph_json() -> String {
    global().graph.to_json()
}

/// Removes all nodes and parameters from the global compute graph.
#[pyfunction]
fn clear_graph() {
    let held = {
        let mut g = global();
        g.graph = GraphBuilder::new();
        g.epoch += 1;
        (
            std::mem::take(&mut g.functions),
            std::mem::take(&mut g.parameter_values),
            std::mem::take(&mut g.input_values),
            std::mem::take(&mut g.input_transforms),
            std::mem::take(&mut g.tables),
            std::mem::take(&mut g.deciders),
            std::mem::take(&mut g.jobs),
            std::mem::take(&mut g.instances),
        )
    };
    // Dropped without the lock: finalizers may call back into Plexure.
    drop(held);
}

/// The node functions of the global graph, for the worker.
#[pyfunction]
fn node_functions(py: Python<'_>) -> Vec<Py<PyAny>> {
    global().functions.iter().map(|f| f.clone_ref(py)).collect()
}

/// For every node, what the worker tells of its result for the conditional
/// bindings it decides: `None`, or its type and `[(label, value)]` of the
/// choices if it has any.
#[pyfunction]
fn node_decisions(py: Python<'_>) -> PyResult<Vec<Option<Bound<'_, PyTuple>>>> {
    let g = global();
    let node_count = g.graph.nodes.len();
    (0..node_count)
        .map(|i| {
            let Some(decider) = g
                .deciders
                .get(i)
                .and_then(Option::as_ref)
                .filter(|d| d.used)
            else {
                return Ok(None);
            };
            let options = match &decider.choice {
                None => None,
                Some(choice) => {
                    let pairs = choice.choices.options.iter().zip(&choice.values);
                    let pairs: Vec<_> = pairs
                        .map(|(label, value)| (label.clone(), value.clone_ref(py)))
                        .collect();
                    Some(PyList::new(py, pairs)?)
                }
            };
            Ok(Some(PyTuple::new(
                py,
                [
                    decider.ty.clone().into_pyobject(py)?.into_any(),
                    options.map_or_else(|| py.None().into_bound(py), Bound::into_any),
                ],
            )?))
        })
        .collect()
}

/// For every node, the values of its inputs with choices, by input name (used by
/// the worker).
#[pyfunction]
fn node_choices(py: Python<'_>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let g = global();
    g.graph
        .nodes
        .iter()
        .zip(&g.input_values)
        .map(|(node, values)| {
            let choices = PyDict::new(py);
            for (input, values) in node.inputs.iter().zip(values) {
                if let Some(values) = values {
                    let values = values.iter().map(|v| v.clone_ref(py));
                    choices.set_item(&input.name, PyList::new(py, values)?)?;
                }
            }
            Ok(choices)
        })
        .collect()
}

/// For every node, the functions applied to what its inputs are given, by input
/// name (used by the worker).
#[pyfunction]
fn node_transforms(py: Python<'_>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let g = global();
    g.graph
        .nodes
        .iter()
        .zip(&g.input_transforms)
        .map(|(node, functions)| {
            let transforms = PyDict::new(py);
            for (input, function) in node.inputs.iter().zip(functions) {
                if let Some(function) = function {
                    transforms.set_item(&input.name, function.clone_ref(py))?;
                }
            }
            Ok(transforms)
        })
        .collect()
}

/// What a table is read into: the model class, `None` or `(field, passed as,
/// class)` of its shape, and per other field `(passed as, choices or None,
/// multiple)`.
fn table_info<'py>(
    py: Python<'py>,
    g: &Global,
    table: plexure_core::graph::MetadataId,
) -> PyResult<Option<Bound<'py, PyTuple>>> {
    let (Some(class), Some(declared)) = (g.tables.get(table.0), g.graph.table(table)) else {
        return Ok(None);
    };
    let fields = class
        .fields
        .iter()
        .zip(&declared.fields)
        .map(|((passed, values), field)| {
            let choices = match (&field.choices, values) {
                (Some(choices), Some(values)) => {
                    let values = values.iter().map(|v| v.clone_ref(py));
                    let values = PyList::new(py, values)?;
                    let options = PyList::new(py, &choices.options)?;
                    Some((options, values))
                }
                _ => None,
            };
            let multiple = field.choices.as_ref().is_some_and(|c| c.multiple);
            (passed, choices, multiple).into_pyobject(py)
        })
        .collect::<PyResult<Vec<_>>>()?;
    let shape = class
        .shape
        .as_ref()
        .map(|(name, passed, class)| (name, passed, class.clone_ref(py)));
    let info = (class.class.clone_ref(py), shape, fields);
    Ok(Some(info.into_pyobject(py)?))
}

/// For every node, what the tables its inputs are bound to are read into, by
/// input name (see `table_info`).
#[pyfunction]
fn node_annotations(py: Python<'_>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let g = global();
    g.graph
        .nodes
        .iter()
        .map(|node| {
            let inputs = PyDict::new(py);
            for input in &node.inputs {
                let Binding::Table { table, .. } = input.binding else {
                    continue;
                };
                if let Some(info) = table_info(py, &g, table)? {
                    inputs.set_item(&input.name, info)?;
                }
            }
            Ok(inputs)
        })
        .collect()
}

/// For every table, in the order of the graph, what it is read into, or `None`
/// (see `table_info`); the worker makes instances to say what `str()` of them is.
#[pyfunction]
fn table_classes(py: Python<'_>) -> PyResult<Vec<Option<Bound<'_, PyTuple>>>> {
    let g = global();
    (0..g.tables.len())
        .map(|i| table_info(py, &g, plexure_core::graph::MetadataId(i)))
        .collect()
}

/// The size plots of exports are drawn at, as the export window of the UI has it:
/// the resolution in percent of the figure's own.
const EXPORT_DPI_PERCENT: u32 = 200;

/// `plexure.Range(start, stop, step)`: the numbers from `start` on, `step` apart,
/// up to `stop` (included if it is hit), the values of an axis of a job.
#[pyclass(module = "plexure", frozen, name = "Range")]
struct AxisRange {
    start: Py<PyAny>,
    stop: Py<PyAny>,
    step: Py<PyAny>,
}

#[pymethods]
impl AxisRange {
    #[new]
    fn new(start: Py<PyAny>, stop: Py<PyAny>, step: Py<PyAny>) -> Self {
        Self { start, stop, step }
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let text =
            |value: &Py<PyAny>| -> PyResult<String> { Ok(value.bind(py).repr()?.to_string()) };
        Ok(format!(
            "plexure.Range({}, {}, {})",
            text(&self.start)?,
            text(&self.stop)?,
            text(&self.step)?
        ))
    }
}

/// `plexure.ALL` and `plexure.RECENT`: what an axis of a job takes from the
/// parameter.
#[pyclass(module = "plexure", frozen, name = "AxisValues")]
struct AxisChoice {
    all: bool,
}

#[pymethods]
impl AxisChoice {
    fn __repr__(&self) -> &'static str {
        if self.all {
            "plexure.ALL"
        } else {
            "plexure.RECENT"
        }
    }
}

/// `plexure.Export(path, width=, height=)`: where a job writes the result of a
/// node, with the size to draw a plot at.
#[pyclass(module = "plexure", frozen, name = "Export")]
struct ExportOf {
    #[pyo3(get)]
    path: String,
    #[pyo3(get)]
    width: Option<u32>,
    #[pyo3(get)]
    height: Option<u32>,
}

#[pymethods]
impl ExportOf {
    #[new]
    #[pyo3(signature = (path, *, width=None, height=None))]
    fn new(path: &Bound<'_, PyAny>, width: Option<u32>, height: Option<u32>) -> PyResult<Self> {
        let path = path_text(path).ok_or_else(|| {
            PyTypeError::new_err("the path of an Export is a str or a pathlib.Path")
        })?;
        match (width, height) {
            (None, None) => {}
            (Some(width), Some(height)) => {
                for (what, size) in [("width", width), ("height", height)] {
                    if !plexure_core::PLOT_SIZES.contains(&size) {
                        return Err(PyValueError::new_err(format!(
                            "the {what} of an Export is {} to {} pixels, not {size}",
                            plexure_core::PLOT_SIZES.start(),
                            plexure_core::PLOT_SIZES.end()
                        )));
                    }
                }
            }
            _ => {
                return Err(PyValueError::new_err(
                    "an Export has both a width and a height, or neither",
                ));
            }
        }
        Ok(Self {
            path,
            width,
            height,
        })
    }

    fn __repr__(&self, py: Python<'_>) -> PyResult<String> {
        let path = PyString::new(py, &self.path).repr()?;
        Ok(match (self.width, self.height) {
            (Some(w), Some(h)) => format!("plexure.Export({path}, width={w}, height={h})"),
            _ => format!("plexure.Export({path})"),
        })
    }
}

/// The values one parameter takes in a job, as the file wrote them.
enum DeclaredValues {
    List(Vec<Py<PyAny>>),
    Range(Py<PyAny>, Py<PyAny>, Py<PyAny>),
    All,
    Recent,
}

/// What an export of a job is as declared: the node, where, and the size of a plot.
struct DeclaredExport {
    node: Py<PyAny>,
    path: String,
    size: Option<(u32, u32)>,
}

/// A job as `plexure.job` was called, checked as far as Python's types go. What it
/// names is looked up when the file has been imported ([`jobs_json`]).
struct JobDecl {
    name: String,
    targets: Vec<Py<PyAny>>,
    confirmed: Vec<Py<PyAny>>,
    axes: Vec<(Py<PyAny>, DeclaredValues)>,
    exports: Vec<DeclaredExport>,
    base: Option<String>,
    automatic: bool,
    parallel: u32,
}

/// The items of a list, tuple or set, or `value` alone if it is a node.
fn nodes_of(what: &str, value: &Bound<'_, PyAny>) -> PyResult<Vec<Py<PyAny>>> {
    if value.cast::<Node>().is_ok() {
        return Ok(vec![value.clone().unbind()]);
    }
    items_of(value).ok_or_else(|| {
        PyTypeError::new_err(format!(
            "`{what}` is a list of nodes, not {}",
            value
                .get_type()
                .qualname()
                .map_or_else(|_| "?".into(), |n| n.to_string())
        ))
    })
}

/// The items of a list, tuple, set or frozenset.
fn items_of(value: &Bound<'_, PyAny>) -> Option<Vec<Py<PyAny>>> {
    let is_sequence = value.is_instance_of::<PyList>()
        || value.is_instance_of::<PyTuple>()
        || value.is_instance_of::<PySet>()
        || value.is_instance_of::<PyFrozenSet>();
    if !is_sequence {
        return None;
    }
    let items = value.try_iter().ok()?;
    items
        .map(|item| item.map(Bound::unbind))
        .collect::<PyResult<_>>()
        .ok()
}

/// What an axis of a job is given: a list of values, `Range(...)`, `ALL` or `RECENT`.
fn declared_values(value: &Bound<'_, PyAny>) -> PyResult<DeclaredValues> {
    let py = value.py();
    if let Ok(range) = value.cast::<AxisRange>() {
        let range = range.get();
        return Ok(DeclaredValues::Range(
            range.start.clone_ref(py),
            range.stop.clone_ref(py),
            range.step.clone_ref(py),
        ));
    }
    if let Ok(choice) = value.cast::<AxisChoice>() {
        return Ok(if choice.get().all {
            DeclaredValues::All
        } else {
            DeclaredValues::Recent
        });
    }
    match items_of(value) {
        Some(items) => Ok(DeclaredValues::List(items)),
        None => Err(PyTypeError::new_err(format!(
            "the values of an axis are a list, plexure.Range(start, stop, step), plexure.ALL \
             or plexure.RECENT, not {}",
            value.repr()?
        ))),
    }
}

/// Declares a job of the file: nodes which keep results (or whose images and
/// plots are exported) computed for many values of their parameters in the
/// background, and written to files if `exports` says so. It is listed with the
/// jobs of the file, which can be run, paused and cancelled but not changed
/// there. What is wrong with it is shown on the job, not raised here.
///
/// `axes` maps parameters (the `Parameter`, or its label as `plexure job` names
/// it) to their values: a list, `plexure.Range(start, stop, step)`,
/// `plexure.ALL` (every choice) or `plexure.RECENT`. `exports` maps nodes to the
/// path of the file, with `{node}`, `{index}` and the labels of the axes in
/// braces (empty: the default), or to `plexure.Export(path, width=, height=)`.
#[pyfunction]
#[pyo3(signature = (
    name, *, targets, confirmed=None, axes=None, exports=None, base=None, automatic=false,
    parallel=1
))]
#[allow(clippy::too_many_arguments)]
fn job(
    name: &str,
    targets: &Bound<'_, PyAny>,
    confirmed: Option<&Bound<'_, PyAny>>,
    axes: Option<&Bound<'_, PyDict>>,
    exports: Option<&Bound<'_, PyDict>>,
    base: Option<&Bound<'_, PyAny>>,
    automatic: bool,
    parallel: i64,
) -> PyResult<()> {
    if name.trim().is_empty() {
        return Err(PyValueError::new_err("a job needs a name"));
    }
    let parallel = u32::try_from(parallel)
        .ok()
        .filter(|n| *n >= 1)
        .ok_or_else(|| PyValueError::new_err("`parallel` is at least 1"))?;
    let targets = nodes_of("targets", targets)?;
    let confirmed = match confirmed {
        Some(confirmed) => nodes_of("confirmed", confirmed)?,
        None => Vec::new(),
    };
    let mut declared_axes = Vec::new();
    for (key, values) in axes.into_iter().flat_map(|d| d.iter()) {
        declared_axes.push((key.unbind(), declared_values(&values)?));
    }
    let mut declared_exports = Vec::new();
    for (node, target) in exports.into_iter().flat_map(|d| d.iter()) {
        let (path, size) = if let Ok(export) = target.cast::<ExportOf>() {
            let export = export.get();
            (export.path.clone(), export.width.zip(export.height))
        } else if let Some(path) = path_text(&target) {
            (path, None)
        } else {
            return Err(PyTypeError::new_err(format!(
                "an export is a path or plexure.Export(path, ...), not {}",
                target.repr()?
            )));
        };
        declared_exports.push(DeclaredExport {
            node: node.unbind(),
            path,
            size,
        });
    }
    let base = match base {
        Some(base) if !base.is_none() => Some(
            path_text(base)
                .ok_or_else(|| PyTypeError::new_err("`base` is a str or a pathlib.Path"))?,
        ),
        _ => None,
    };
    global().jobs.push(JobDecl {
        name: name.to_owned(),
        targets,
        confirmed,
        axes: declared_axes,
        exports: declared_exports,
        base,
        automatic,
        parallel,
    });
    Ok(())
}

/// The name of `value`, a node of the global graph; or why it is not one.
fn node_name(g: &Global, value: &Bound<'_, PyAny>) -> Result<String, String> {
    let Ok(node) = value.cast::<Node>() else {
        let shown = value.repr().map_or_else(|_| "?".into(), |r| r.to_string());
        return Err(format!(
            "{shown} is not a node: name the decorated function"
        ));
    };
    let node = node.get();
    if node.library {
        return Err(library::refuse_library(&node.name).to_string());
    }
    if node.epoch != g.epoch || g.graph.nodes.get(node.id.0).is_none() {
        return Err(format!(
            "the node `{}` was made before `clear_graph` and is gone",
            node.name
        ));
    }
    Ok(node.name.clone())
}

/// The parameter `key` of an axis names, a `Parameter`, a node defining one, or a
/// label.
fn axis_key(
    g: &Global,
    graph: &plexure_core::Graph,
    key: &Bound<'_, PyAny>,
) -> Result<ParamKey, String> {
    if let Ok(parameter) = key.cast::<Parameter>() {
        let parameter = parameter.get();
        let id = *parameter.id.lock().unwrap_or_else(PoisonError::into_inner);
        return match id {
            Some(parameter_id) if parameter.epoch == g.epoch => Ok(ParamKey::Explicit {
                parameter: parameter_id,
            }),
            _ => Err(format!(
                "{} is bound to no input of any node, so no job can vary it",
                parameter.__repr__()
            )),
        };
    }
    if let Ok(node) = key.cast::<Node>() {
        let node = node.get();
        return match node.parameter {
            Some(parameter) if node.epoch == g.epoch => Ok(ParamKey::Explicit { parameter }),
            _ => Err(format!("the node `{}` defines no parameter", node.name)),
        };
    }
    match key.extract::<String>() {
        Ok(label) => resolve_parameter(graph, &label),
        Err(_) => Err(format!(
            "an axis names a Parameter or its label, not {}",
            key.repr().map_or_else(|_| "?".into(), |r| r.to_string())
        )),
    }
}

/// The text of each of `items`, as it would be entered for `key`; what cannot be
/// one is told in `problems`.
fn axis_texts(
    py: Python<'_>,
    g: &Global,
    graph: &plexure_core::Graph,
    key: ParamKey,
    items: &[&Py<PyAny>],
    problems: &mut Vec<String>,
) -> PyResult<Vec<String>> {
    let mut texts = Vec::new();
    for item in items {
        let item = item.bind(py);
        match entered_text(py, g, graph, key, item)? {
            Some(text) => texts.push(text),
            // Entered as the UI has it: the core checks it against what it takes.
            None => match item.extract::<String>() {
                Ok(text) => texts.push(text),
                Err(_) => problems.push(format!(
                    "`{}` cannot be {}: it is of type `{}`",
                    graph.parameter_label(key),
                    item.repr()?,
                    graph.parameter_type(key)
                )),
            },
        }
    }
    Ok(texts)
}

/// The jobs the file declared, as the worker reports them: a JSON list of
/// `{"job": ..., "problems": [...]}` (see `plexure_core::CodeJob`).
#[pyfunction]
fn jobs_json(py: Python<'_>) -> PyResult<String> {
    let g = global();
    let graph = g.graph.clone().build().map_err(graph_error)?;
    let mut found: Vec<CodeJob> = Vec::new();
    for (position, decl) in g.jobs.iter().enumerate() {
        let mut problems = Vec::new();
        if g.jobs[..position].iter().any(|d| d.name == decl.name) {
            problems.push(format!(
                "another job of the file is called `{}`: names are unique",
                decl.name
            ));
        }
        let mut names = |what: &str, list: &[Py<PyAny>]| -> Vec<String> {
            let mut names = Vec::new();
            for object in list {
                match node_name(&g, object.bind(py)) {
                    Ok(name) if !names.contains(&name) => names.push(name),
                    Ok(_) => {}
                    Err(why) => problems.push(format!("{what}: {why}")),
                }
            }
            names
        };
        let targets = names("targets", &decl.targets);
        let confirmed = names("confirmed", &decl.confirmed);
        let mut axes: Vec<JobAxis> = Vec::new();
        for (key, values) in &decl.axes {
            let key = match axis_key(&g, &graph, key.bind(py)) {
                Ok(key) => key,
                Err(why) => {
                    problems.push(why);
                    continue;
                }
            };
            let label = graph.parameter_label(key);
            if graph.parameter_kind(key).is_none() {
                problems.push(format!("`{label}` cannot be given a value"));
                continue;
            }
            if axes.iter().any(|a| a.label == label) {
                problems.push(format!("`{label}` is given values twice"));
                continue;
            }
            let values = match values {
                DeclaredValues::List(items) => {
                    let items: Vec<&Py<PyAny>> = items.iter().collect();
                    let values = axis_texts(py, &g, &graph, key, &items, &mut problems)?;
                    AxisSpec::List { values }
                }
                DeclaredValues::Range(start, stop, step) => {
                    let ends = [start, stop, step];
                    let texts = axis_texts(py, &g, &graph, key, &ends, &mut problems)?;
                    let Ok([start, stop, step]) = <[String; 3]>::try_from(texts) else {
                        continue;
                    };
                    AxisSpec::Range { start, stop, step }
                }
                DeclaredValues::All => AxisSpec::AllChoices,
                DeclaredValues::Recent => AxisSpec::Recent,
            };
            axes.push(JobAxis {
                label,
                ty: graph.parameter_type(key).to_owned(),
                values,
            });
        }
        let mut job_exports = Vec::new();
        for export in &decl.exports {
            let node = match node_name(&g, export.node.bind(py)) {
                Ok(node) => node,
                Err(why) => {
                    problems.push(format!("exports: {why}"));
                    continue;
                }
            };
            let plot = export.size.map(|(width, height)| plexure_core::PlotRender {
                backend: plexure_core::PlotBackend::Agg,
                size: Some(plexure_core::RenderSize {
                    width,
                    height,
                    dpi_percent: EXPORT_DPI_PERCENT,
                }),
            });
            job_exports.push(JobExportSpec {
                node,
                path: export.path.clone(),
                plot,
            });
        }
        found.push(CodeJob {
            job: JobSpec {
                name: decl.name.clone(),
                targets,
                confirmed,
                axes,
                automatic: decl.automatic,
                parallel: decl.parallel,
                exports: job_exports,
                base: decl.base.clone(),
                ..JobSpec::default()
            },
            problems,
        });
    }
    Ok(CodeJob::list_json(&found))
}

#[pymodule]
fn _plexure(m: &Bound<'_, PyModule>) -> PyResult<()> {
    plexure_ext::register();
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(node, m)?)?;
    m.add_function(wrap_pyfunction!(query, m)?)?;
    m.add_class::<Query>()?;
    m.add_function(wrap_pyfunction!(metadata, m)?)?;
    m.add_class::<MetadataDecorator>()?;
    m.add_function(wrap_pyfunction!(bind, m)?)?;
    m.add_function(wrap_pyfunction!(override_values, m)?)?;
    m.add_function(wrap_pyfunction!(select, m)?)?;
    m.add_function(wrap_pyfunction!(setter, m)?)?;
    m.add_class::<Setter>()?;
    m.add_class::<ConditionalSource>()?;
    m.add_function(wrap_pyfunction!(conditional, m)?)?;
    m.add_function(wrap_pyfunction!(node_decisions, m)?)?;
    m.add_function(wrap_pyfunction!(image, m)?)?;
    m.add_function(wrap_pyfunction!(_is_color, m)?)?;
    m.add_function(wrap_pyfunction!(plot, m)?)?;
    m.add_function(wrap_pyfunction!(view, m)?)?;
    m.add_function(wrap_pyfunction!(claimed_plugin, m)?)?;
    m.add_function(wrap_pyfunction!(graph_json, m)?)?;
    m.add_function(wrap_pyfunction!(clear_graph, m)?)?;
    m.add_function(wrap_pyfunction!(node_functions, m)?)?;
    m.add_function(wrap_pyfunction!(node_choices, m)?)?;
    m.add_function(wrap_pyfunction!(node_transforms, m)?)?;
    m.add_class::<Transform>()?;
    m.add_class::<Override>()?;
    m.add_function(wrap_pyfunction!(node_annotations, m)?)?;
    m.add_function(wrap_pyfunction!(table_classes, m)?)?;
    m.add_function(wrap_pyfunction!(job, m)?)?;
    m.add_function(wrap_pyfunction!(jobs_json, m)?)?;
    m.add_class::<AxisRange>()?;
    m.add_class::<AxisChoice>()?;
    m.add_class::<ExportOf>()?;
    m.add("ALL", AxisChoice { all: true }.into_pyobject(m.py())?)?;
    m.add("RECENT", AxisChoice { all: false }.into_pyobject(m.py())?)?;
    m.add_class::<Node>()?;
    m.add_class::<ToConnect>()?;
    m.add_function(wrap_pyfunction!(library::library, m)?)?;
    m.add_class::<Parameter>()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn delegates_to_core() {
        assert_eq!(super::add(2, 3), 5);
        assert_eq!(super::version(), plexure_core::version());
    }
}
