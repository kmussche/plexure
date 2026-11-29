//! Python bindings (module `plexure._plexure`). Thin wrappers around `plexure-core`.
//!
//! `node`, `bind`, `image`, `plot` and `Parameter` build up the *global* compute graph, which lives
//! in this module and is exposed to Python as a JSON document (`graph_json`).

use plexure_core::table::DATAFRAME;
use plexure_core::{
    Binding, Choices, PersistMode, DefaultValue, FIGURE, Graph, GraphError, ImageSpec, Input, Kind,
    Limits, NodeId, PIL_IMAGE, PLEXURE_IMAGE, PLOTNINE, ParamId, PlotSettings, ResultKind, ViewKind, Selector, Storage,
    ValueChoice, ValueType,
};
use plexure_core::database::check_mode;
use plexure_core::ParamKey;
use plexure_core::graph::{Annotate as AnnotateSpec, Layer, LayerField, ShapeKind};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple, PyType};
use std::cmp::Ordering;
use std::collections::{BTreeSet, HashSet};
use std::sync::{Mutex, MutexGuard, PoisonError};

/// The global compute graph. `epoch` changes on `clear_graph`, so that objects
/// created before are recognised as stale instead of aliasing new ones.
struct Global {
    graph: Graph,
    /// The node functions, indexed like the graph's nodes.
    functions: Vec<Py<PyAny>>,
    /// The values of explicit parameters with choices, indexed like the graph's
    /// parameters.
    parameter_values: Vec<Option<Vec<Py<PyAny>>>>,
    /// The same of every input of every node.
    input_values: Vec<Vec<Option<Vec<Py<PyAny>>>>>,
    /// The classes of the layers of annotations of every node.
    layers: Vec<Vec<LayerClass>>,
    epoch: u64,
}

static GLOBAL: Mutex<Global> = Mutex::new(Global {
    graph: Graph {
        nodes: Vec::new(),
        parameters: Vec::new(),
    },
    functions: Vec::new(),
    parameter_values: Vec::new(),
    input_values: Vec::new(),
    layers: Vec::new(),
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

/// Returns the plexure version.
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
    fn clone_values(&self, py: Python<'_>) -> Vec<Py<PyAny>> {
        self.values.iter().map(|v| v.clone_ref(py)).collect()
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
        _ => None,
    }
}

/// Renders a type annotation as text.
fn annotation_text(obj: &Bound<'_, PyAny>) -> PyResult<String> {
    if obj.is_none() {
        return Ok("None".into());
    }
    if obj.is_instance_of::<PyType>() && !obj.hasattr("__origin__")? {
        let name: String = obj.getattr("__qualname__")?.extract()?;
        // Told apart from other libraries' data frames, images and figures.
        if matches!(name.as_str(), "DataFrame" | "Image" | "Figure" | "ggplot") {
            let module: String = obj.getattr("__module__")?.extract()?;
            match (name.as_str(), module.split('.').next()) {
                ("DataFrame", Some("polars")) => return Ok(DATAFRAME.into()),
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
    Ok(text.replace("plexure._shapes.", "plexure.").replace("plexure._image.", "plexure."))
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
        DATAFRAME => return Ok(Some(ResultKind::Frame)),
        PIL_IMAGE => return Ok(Some(ResultKind::Picture)),
        // Not stored: that would lose its overlays.
        PLEXURE_IMAGE => return Ok(None),
        _ => {}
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
            ValueType::Str => PyString::new(py, value).repr()?.extract(),
            ValueType::Bool => Ok(if value == "true" { "True" } else { "False" }.into()),
            ValueType::Float | ValueType::Int => Ok(value.clone()),
        }
    };
    let mut labels = values
        .iter()
        .map(|value| match ty {
            ValueType::Str if !value.is_empty() => Ok(value.clone()),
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

/// What `given` says about a parameter of type `ty` (as text).
fn limits_of(ty: &str, choice: Option<&Choice>, given: &Given<'_, '_>) -> PyResult<Limits> {
    let value_type = ValueType::from_annotation(ty).filter(|_| choice.is_none());
    let ranged = [
        ("min", given.min),
        ("max", given.max),
        ("step", given.step),
    ];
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
        use ValueType::{Bool, Float, Int, Str};
        let t = allowed("choices", &[Float, Int, Bool, Str])?;
        limits.choices = Some(value_choices(t, choices)?);
    }

    for (name, value) in ranged {
        let Some(value) = value else { continue };
        let t = allowed(name, &[ValueType::Float, ValueType::Int])?;
        let text = entered(t, value, name)?;
        match name {
            "min" => limits.min = Some(text),
            "max" => limits.max = Some(text),
            _ => {
                let positive = plexure_core::value::compare(t, &text, "0") == Some(Ordering::Greater);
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
    if limits.min_length.zip(limits.max_length).is_some_and(|(a, b)| a > b) {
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
                let value = entered(t, default, "default")?;
                if limits.choices.is_some() {
                    limits
                        .entry(t, &value)
                        .ok_or_else(|| refused("it is not one of the choices".into()))?
                } else {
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
        choices=None, default=None, description=None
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
    ) -> PyResult<Self> {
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
        };
        let limits = limits_of(&ty, choice.as_ref(), &given)?;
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
        let alias = cls.py().import("plexure._alias")?.getattr("ParameterAlias")?;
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
        if format!("Parameter[{}]", self.ty) != annotation {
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
        let said = |name: &str, value: &Option<String>| {
            value.as_ref().map(|v| format!("{name}={v}"))
        };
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
        format!("Parameter[{}]({})", self.ty, parts.join(", "))
    }
}

impl Parameter {
    /// Its place in the graph, adding it if it is not there yet.
    fn register(&self, py: Python<'_>, g: &mut Global) -> ParamId {
        let mut id = self.id.lock().unwrap_or_else(PoisonError::into_inner);
        *id.get_or_insert_with(|| {
            let id = g.graph.add_parameter(self.ty.clone(), self.name.clone());
            let values = self.choice.as_ref().map(|choice| {
                g.graph.set_parameter_choices(id, choice.choices.clone());
                choice.clone_values(py)
            });
            g.graph.set_parameter_limits(id, self.limits.clone());
            g.parameter_values.push(values);
            id
        })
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
}

/// All stored results of a node, as `query` gives them to `bind`.
#[pyclass(module = "plexure", frozen)]
struct Query {
    node: Py<Node>,
}

#[pymethods]
impl Query {
    fn __repr__(&self) -> String {
        format!("query({})", self.node.get().name)
    }
}

/// Binds an input to all results the database has of a `persist` node, as a Polars data
/// frame: `@bind(experiments=query(experiment))`.
#[pyfunction]
fn query(node: &Bound<'_, PyAny>) -> PyResult<Query> {
    let Ok(node) = node.cast::<Node>() else {
        return Err(PyTypeError::new_err(format!(
            "`query` takes a node, not {}",
            node.get_type().qualname()?
        )));
    };
    let of = node.get();
    let g = global();
    if of.epoch != g.epoch {
        return Err(PyValueError::new_err(format!(
            "`query({})`: the node is from before `clear_graph`",
            of.name
        )));
    }
    let refused = |why: &str| {
        Err(PyValueError::new_err(format!(
            "`query({})`: {why}",
            of.name
        )))
    };
    let Some(stored) = g.graph.node(of.id) else {
        return refused("there is no such node");
    };
    if !stored.storage.persist {
        return refused("only nodes with `persist` can be queried");
    }
    if ValueType::from_annotation(&stored.returns).is_none() {
        return refused("only nodes returning float, int, bool or str can be queried");
    }
    Ok(Query {
        node: node.clone().unbind(),
    })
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

/// A function reporting progress, as `progress` gives it to `bind`.
#[pyclass(module = "plexure", frozen, name = "Progress")]
struct Progress;

#[pymethods]
impl Progress {
    fn __repr__(&self) -> &'static str {
        "progress()"
    }
}

/// Binds an input to a function with which the node says how far it is:
/// `@bind(set_progress=progress())`.
#[pyfunction]
fn progress() -> Progress {
    Progress
}

/// A function telling whether to stop, as `cancel` gives it to `bind`.
#[pyclass(module = "plexure", frozen, name = "Cancel")]
struct Cancel;

#[pymethods]
impl Cancel {
    fn __repr__(&self) -> &'static str {
        "cancel()"
    }
}

/// Binds an input to a function telling whether the node is to stop:
/// `@bind(cancel=cancel())`.
#[pyfunction]
fn cancel() -> Cancel {
    Cancel
}

/// What a bind decoration binds an input to.
enum Source {
    Progress,
    Cancel,
    Setter(Target),
    Node(Py<Node>),
    Query(Py<Node>),
    Annotations {
        node: Py<Node>,
        layer: usize,
        all: bool,
    },
    Parameter(Py<Parameter>),
}

impl Source {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        match self {
            Self::Progress => Self::Progress,
            Self::Cancel => Self::Cancel,
            Self::Setter(t) => Self::Setter(t.clone_ref(py)),
            Self::Node(n) => Self::Node(n.clone_ref(py)),
            Self::Query(n) => Self::Query(n.clone_ref(py)),
            Self::Annotations { node, layer, all } => Self::Annotations {
                node: node.clone_ref(py),
                layer: *layer,
                all: *all,
            },
            Self::Parameter(p) => Self::Parameter(p.clone_ref(py)),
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

    /// The epoch it is from, and its place in the graph if it has one.
    fn place(&self) -> (u64, Option<ParamId>) {
        match self {
            Self::Node(n) => (n.get().epoch, n.get().parameter),
            Self::Parameter(p) => {
                let p = p.get();
                (p.epoch, *p.id.lock().unwrap_or_else(PoisonError::into_inner))
            }
        }
    }

    /// Its place in the graph, adding it if it is not there yet.
    fn register(&self, py: Python<'_>, g: &mut Global) -> Option<ParamId> {
        match self {
            Self::Node(n) => n.get().parameter,
            Self::Parameter(p) => Some(p.get().register(py, g)),
        }
    }

    /// `value`, given for `what`.
    fn of(what: &str, value: &Bound<'_, PyAny>) -> PyResult<Self> {
        if let Ok(parameter) = value.cast::<Parameter>() {
            return Ok(Self::Parameter(parameter.clone().unbind()));
        }
        match value.cast::<Node>() {
            Ok(node) if node.get().parameter.is_some() => Ok(Self::Node(node.clone().unbind())),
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
    /// What the user can draw on them.
    layers: Vec<(Layer, LayerClass)>,
    /// The parameters annotations are kept by, if said.
    key: Option<Vec<KeyEntry>>,
}

/// The Python side of a layer of annotations, which the worker makes them with.
struct LayerClass {
    /// The shape or model class.
    class: Py<PyAny>,
    /// Of a model: what its shape is passed as, and the shape's class.
    shape: Option<(String, Py<PyAny>)>,
    /// Of its other fields, in the order of [`Layer::fields`]: what each is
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
                .map(|(name, class)| (name.clone(), class.clone_ref(py))),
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

/// A parameter given in `annotation_key`.
enum KeyEntry {
    Parameter(Py<Parameter>),
    /// The name of an input, or of a parameter as shown (`node.input`).
    Name(String),
}

impl ImageUse {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        Self {
            spec: self.spec.clone(),
            overlays: self.overlays.iter().map(|n| n.clone_ref(py)).collect(),
            layers: self
                .layers
                .iter()
                .map(|(layer, class)| (layer.clone(), class.clone_ref(py)))
                .collect(),
            key: self.key.as_ref().map(|key| {
                key.iter()
                    .map(|entry| match entry {
                        KeyEntry::Parameter(p) => KeyEntry::Parameter(p.clone_ref(py)),
                        KeyEntry::Name(name) => KeyEntry::Name(name.clone()),
                    })
                    .collect()
            }),
        }
    }
}

/// A function with `bind`, `select`, `image` or `plot` decorations applied, waiting
/// for `node`.
#[pyclass(module = "plexure", frozen)]
struct BoundFunction {
    func: Py<PyAny>,
    bindings: Vec<(String, Source)>,
    select: Vec<(String, Target)>,
    image: Option<ImageUse>,
    plot: Option<PlotSettings>,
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
                select: bound
                    .select
                    .iter()
                    .map(|(n, t)| (n.clone(), t.clone_ref(py)))
                    .collect(),
                image: bound.image.as_ref().map(|i| i.clone_ref(py)),
                plot: bound.plot,
            });
        }
        if !target.is_callable() {
            return Err(PyTypeError::new_err(format!(
                "`{decorator}` can only decorate a function"
            )));
        }
        Ok(Self {
            func: target.clone().unbind(),
            bindings: Vec::new(),
            select: Vec::new(),
            image: None,
            plot: None,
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
/// `@node()`. With `annotate`, the user can draw such shapes on them, which are
/// kept by the parameters of `annotation_key`.
#[pyfunction]
#[pyo3(signature = (dims=None, vmin=None, vmax=None, *, overlay=None, annotate=None, annotation_key=None))]
fn image(
    dims: Option<&str>,
    vmin: Option<f64>,
    vmax: Option<f64>,
    overlay: Option<&Bound<'_, PyAny>>,
    annotate: Option<&Bound<'_, PyAny>>,
    annotation_key: Option<&Bound<'_, PyAny>>,
) -> PyResult<ImageDecorator> {
    let layers = annotate.map(annotation_layers).transpose()?.unwrap_or_default();
    let key = annotation_key.map(key_entries).transpose()?;
    if key.is_some() && layers.is_empty() {
        return Err(PyTypeError::new_err("`annotation_key` needs `annotate`"));
    }
    let overlays = overlay.map(overlay_nodes).transpose()?.unwrap_or_default();
    let spec = match dims {
        Some(dims) => Some(ImageSpec::new(dims, vmin, vmax).map_err(PyValueError::new_err)?),
        None if vmin.is_some() || vmax.is_some() => {
            return Err(PyTypeError::new_err("vmin and vmax need dims"));
        }
        None if overlays.is_empty() && layers.is_empty() => {
            return Err(PyTypeError::new_err("`image` needs dims, overlay or annotate"));
        }
        None => None,
    };
    Ok(ImageDecorator {
        image: ImageUse {
            spec,
            overlays,
            layers,
            key,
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
            Ok(node) if node.get().parameter.is_none() => node.clone().unbind(),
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

/// The layer of annotations of the class `class`: a shape, or a model with one.
fn layer_of(class: &Bound<'_, PyAny>) -> PyResult<(Layer, LayerClass)> {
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
    let name = || -> PyResult<String> { class.getattr("__name__")?.extract() };
    if let Some(kind) = kind_of(class)? {
        let layer = Layer {
            name: name()?,
            shape: kind,
            fields: Vec::new(),
        };
        let class = LayerClass {
            class: class.clone().unbind(),
            shape: None,
            fields: Vec::new(),
        };
        return Ok((layer, class));
    }
    let models = py.import("plexure._models")?;
    if !models.call_method1("is_model", (class,))?.is_truthy()? {
        return Err(PyTypeError::new_err(format!(
            "annotations can be plexure.Rectangle, Point or Polygon, or a dataclass or \
             pydantic model with one of them, not {}",
            class.repr()?
        )));
    }
    let name = name()?;
    let described = models.call_method1("describe", (class,))?;
    let (passed, shape, others): (String, Bound<'_, PyAny>, Bound<'_, PyList>) =
        described.extract()?;
    let Some(kind) = kind_of(&shape)? else {
        return Err(PyTypeError::new_err(format!("{name} has no shape")));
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
        let value_type = ValueType::from_annotation(&ty);
        if choice.is_none() && value_type.is_none() {
            return Err(PyTypeError::new_err(format!(
                "field `{field}` of the annotation model {name} is {ty}, which cannot be \
                 entered: use float, int, bool, str, an enum, a flag or a Literal"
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
            // What a new annotation has until something is entered.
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
    let layer = Layer {
        name,
        shape: kind,
        fields,
    };
    let class = LayerClass {
        class: class.clone().unbind(),
        shape: Some((passed, shape.unbind())),
        fields: values,
    };
    Ok((layer, class))
}

/// The `annotate` argument of `image`.
fn annotation_layers(annotate: &Bound<'_, PyAny>) -> PyResult<Vec<(Layer, LayerClass)>> {
    let mut layers: Vec<(Layer, LayerClass)> = Vec::new();
    for class in listed(annotate)? {
        let layer = layer_of(&class)?;
        // Their tables in the database are told apart by name.
        if layers.iter().any(|(l, _)| l.name == layer.0.name) {
            return Err(PyValueError::new_err(format!(
                "`annotate` has {} more than once",
                layer.0.name
            )));
        }
        layers.push(layer);
    }
    if layers.is_empty() {
        return Err(PyTypeError::new_err("`annotate` is empty"));
    }
    Ok(layers)
}

/// The `annotation_key` argument of `image`.
fn key_entries(key: &Bound<'_, PyAny>) -> PyResult<Vec<KeyEntry>> {
    listed(key)?
        .into_iter()
        .map(|entry| {
            if let Ok(parameter) = entry.cast::<Parameter>() {
                Ok(KeyEntry::Parameter(parameter.clone().unbind()))
            } else if let Ok(name) = entry.extract::<String>() {
                Ok(KeyEntry::Name(name))
            } else {
                Err(PyTypeError::new_err(format!(
                    "`annotation_key` takes parameters and names of inputs, not {}",
                    entry.repr()?
                )))
            }
        })
        .collect()
}

/// The annotations of a node, as `annotations` gives them to `bind`.
#[pyclass(module = "plexure", frozen)]
struct Annotations {
    node: Py<Node>,
    layer: usize,
    all: bool,
}

#[pymethods]
impl Annotations {
    fn __repr__(&self) -> String {
        let all = if self.all { ", all=True" } else { "" };
        format!("annotations({}{all})", self.node.get().name)
    }
}

/// Binds an input to the annotations the user made on the images of a node with
/// `@image(annotate=...)`: a list of shapes, or a Polars data frame by the
/// annotation of the input. They are those of the current parameter values, with
/// `all=True` (data frames only) of all. `shape` says which, if there are
/// several.
#[pyfunction]
#[pyo3(signature = (node, shape=None, *, all=false))]
fn annotations(
    node: &Bound<'_, PyAny>,
    shape: Option<&Bound<'_, PyAny>>,
    all: bool,
) -> PyResult<Annotations> {
    let Ok(node) = node.cast::<Node>() else {
        return Err(PyTypeError::new_err(format!(
            "`annotations` takes a node, not {}",
            node.get_type().qualname()?
        )));
    };
    let of = node.get();
    let g = global();
    let refused = |why: &str| {
        Err(PyValueError::new_err(format!(
            "`annotations({})`: {why}",
            of.name
        )))
    };
    if of.epoch != g.epoch {
        return refused("the node is from before `clear_graph`");
    }
    let Some(annotate) = g.graph.node(of.id).and_then(|n| n.annotate.as_ref()) else {
        return refused("the node has no `@image(annotate=...)`");
    };
    let classes = g.layers.get(of.id.0).map_or(&[][..], Vec::as_slice);
    let layer = match shape {
        Some(wanted) => classes.iter().position(|c| c.class.bind(wanted.py()).is(wanted)),
        None if annotate.layers.len() == 1 => Some(0),
        None => return refused("say which shape: the node has several"),
    };
    let Some(layer) = layer else {
        return refused("the node is not annotated with that shape");
    };
    Ok(Annotations {
        node: node.clone().unbind(),
        layer,
        all,
    })
}

/// That the annotation of the input `input` of `node` fits annotations of
/// `class`; `batch` if the annotated images are a batch.
fn check_annotated_input(
    node: &str,
    input: &str,
    annotation: &Bound<'_, PyAny>,
    class: &Bound<'_, PyAny>,
    batch: bool,
    all: bool,
) -> PyResult<()> {
    if annotation_text(annotation)? == DATAFRAME {
        return Ok(());
    }
    let shape: String = class.getattr("__name__")?.extract()?;
    let why = if all {
        "with all=True it must be annotated polars.DataFrame".to_owned()
    } else {
        // `list[...]`, for a batch `list[list[...]]`, of the class itself.
        let typing = annotation.py().import("typing")?;
        let list = annotation.py().get_type::<PyList>();
        let mut inner = annotation.clone();
        let mut fits = true;
        for _ in 0..if batch { 2 } else { 1 } {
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
        let expected = if batch {
            format!("list[list[{shape}]]")
        } else {
            format!("list[{shape}]")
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
    let settings =
        PlotSettings::new(backend, name.as_deref(), size, interactive)
            .map_err(PyValueError::new_err)?;
    Ok(PlotDecorator { settings })
}

/// Binds inputs of the decorated function to other nodes or to explicit parameters:
/// `@bind(value=some_node, x=some_parameter)`. Apply it below `@node()`.
#[pyfunction]
#[pyo3(signature = (**bindings))]
fn bind(py: Python<'_>, bindings: Option<&Bound<'_, PyDict>>) -> PyResult<Bind> {
    let mut out = Vec::new();
    for (name, value) in bindings.into_iter().flat_map(|d| d.iter()) {
        let name: String = name.extract()?;
        let source = if let Ok(node) = value.cast::<Node>() {
            Source::Node(node.clone().unbind())
        } else if let Ok(param) = value.cast::<Parameter>() {
            Source::Parameter(param.clone().unbind())
        } else if let Ok(query) = value.cast::<Query>() {
            Source::Query(query.get().node.clone_ref(py))
        } else if let Ok(of) = value.cast::<Annotations>() {
            let of = of.get();
            Source::Annotations {
                node: of.node.clone_ref(py),
                layer: of.layer,
                all: of.all,
            }
        } else if let Ok(setter) = value.cast::<Setter>() {
            Source::Setter(setter.get().target.clone_ref(py))
        } else if value.is_instance_of::<Progress>() {
            Source::Progress
        } else if value.is_instance_of::<Cancel>() {
            Source::Cancel
        } else {
            return Err(PyTypeError::new_err(format!(
                "input `{name}` can only be bound to a node, a Parameter, a query, annotations, \
                 a setter, progress() or cancel(), not {}",
                value.get_type().qualname()?
            )));
        };
        out.push((name, source));
    }
    if out.is_empty() {
        return Err(PyTypeError::new_err(
            "`bind` needs at least one input to bind",
        ));
    }
    Ok(Bind { bindings: out })
}

/// The decorator returned by `node()`.
#[pyclass(module = "plexure", frozen)]
struct NodeDecorator {
    browser: bool,
    confirm: bool,
    lazy: bool,
    storage: Storage,
}

#[pymethods]
impl NodeDecorator {
    fn __call__(&self, py: Python<'_>, target: &Bound<'_, PyAny>) -> PyResult<Node> {
        if target.is_instance_of::<Node>() {
            return Err(PyTypeError::new_err("this function is already a node"));
        }
        let (func, bindings, select, image, plot) = match target.cast::<BoundFunction>() {
            Ok(bound) => {
                let bound = bound.get();
                (
                    bound.func.bind(py).clone(),
                    bound
                        .bindings
                        .iter()
                        .map(|(n, s)| (n.as_str(), s))
                        .collect::<Vec<_>>(),
                    bound
                        .select
                        .iter()
                        .map(|(n, t)| (n.as_str(), t))
                        .collect::<Vec<_>>(),
                    bound.image.as_ref(),
                    bound.plot,
                )
            }
            Err(_) => (target.clone(), Vec::new(), Vec::new(), None, None),
        };
        if !func.is_callable() {
            return Err(PyTypeError::new_err("`node` can only decorate a function"));
        }
        let decorations = Decorations {
            select,
            image,
            plot,
        };
        let storage = self.storage.clone();
        // Before registering, so that nothing is added if it is refused.
        if self.lazy && func.is_callable() && returns_parameter(&func)? {
            return Err(PyValueError::new_err(
                "a node returning a Parameter cannot have lazy=True",
            ));
        }
        let node = register(py, &func, &bindings, decorations, self.browser, storage)?;
        if self.confirm {
            global().graph.set_confirm(node.id);
        }
        if self.lazy {
            global().graph.set_lazy(node.id);
        }
        Ok(node)
    }
}

/// Whether the return annotation of `func` is `Parameter[...]`.
fn returns_parameter(func: &Bound<'_, PyAny>) -> PyResult<bool> {
    let py = func.py();
    let kwargs = PyDict::new(py);
    kwargs.set_item("eval_str", true)?;
    let inspect = py.import("inspect")?;
    let signature = inspect.call_method("signature", (func,), Some(&kwargs))?;
    let returns = signature.getattr("return_annotation")?;
    let origin = py
        .import("typing")?
        .call_method1("get_origin", (returns,))?;
    Ok(origin.is(py.get_type::<Parameter>()))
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
        Some(ResultKind::Array) | None => {}
    }
    if image || annotation_text(annotation)? == PLEXURE_IMAGE {
        return Ok(Some(ViewKind::Image));
    }
    // Without having been imported there are no figures.
    let modules = annotation.py().import("sys")?.getattr("modules")?;
    for (module, class) in [("matplotlib.figure", "Figure"), ("plotnine", "ggplot")] {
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
    select: Vec<(&'a str, &'a Target)>,
    image: Option<&'a ImageUse>,
    plot: Option<PlotSettings>,
}

/// The parameters `entries` name among those upstream of the node about to be
/// added, whose inputs are `inputs`.
fn annotation_key(
    g: &Global,
    node: &str,
    inputs: &[Input],
    entries: &[KeyEntry],
) -> PyResult<Vec<ParamKey>> {
    let this = NodeId(g.graph.nodes.len());
    let mut upstream = BTreeSet::new();
    for (i, input) in inputs.iter().enumerate() {
        match input.binding {
            Binding::Implicit => {
                upstream.insert(ParamKey::Implicit {
                    node: this,
                    input: i,
                });
            }
            Binding::Parameter { parameter } => {
                upstream.insert(ParamKey::Explicit { parameter });
            }
            Binding::Node { node } => upstream.extend(g.graph.parameter_set(node)),
            Binding::Annotations {
                node, all: false, ..
            } => upstream.extend(g.graph.annotation_key(node)),
            _ => {}
        }
    }
    let label = |key: ParamKey| match key {
        ParamKey::Implicit { node: of, input } if of == this => {
            inputs.get(input).map(|i| i.name.clone()).unwrap_or_default()
        }
        _ => g.graph.parameter_label(key),
    };
    entries
        .iter()
        .map(|entry| {
            let (found, said) = match entry {
                KeyEntry::Parameter(p) => {
                    let p = p.get();
                    let id = *p.id.lock().unwrap_or_else(PoisonError::into_inner);
                    let key = id
                        .filter(|_| p.epoch == g.epoch)
                        .map(|parameter| ParamKey::Explicit { parameter });
                    let said = p.name.clone().unwrap_or_else(|| "a parameter".into());
                    (key.filter(|key| upstream.contains(key)), said)
                }
                // Also an input which is bound to a parameter or node of that name.
                KeyEntry::Name(name) => {
                    let own = inputs.iter().position(|i| i.name == *name).and_then(|i| {
                        match inputs[i].binding {
                            Binding::Implicit => Some(ParamKey::Implicit {
                                node: this,
                                input: i,
                            }),
                            Binding::Parameter { parameter } => {
                                Some(ParamKey::Explicit { parameter })
                            }
                            _ => None,
                        }
                    });
                    let named = || upstream.iter().copied().find(|&k| label(k) == *name);
                    (own.or_else(named), name.clone())
                }
            };
            found.ok_or_else(|| {
                PyValueError::new_err(format!(
                    "node `{node}`: `annotation_key` has {said}, which is not a parameter \
                     upstream of it"
                ))
            })
        })
        .collect()
}

/// Inspects `func` and adds it to the global graph.
fn register(
    py: Python<'_>,
    func: &Bound<'_, PyAny>,
    bindings: &[(&str, &Source)],
    decorations: Decorations<'_>,
    browser: bool,
    storage: Storage,
) -> PyResult<Node> {
    let name: String = func
        .getattr("__name__")
        .and_then(|n| n.extract())
        .unwrap_or_else(|_| "<callable>".into());
    let doc: Option<String> = func.getattr("__doc__").ok().and_then(|d| d.extract().ok());
    let doc = doc.as_deref().and_then(plexure_core::doc::clean);

    let inspect = py.import("inspect")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("eval_str", true)?;
    let signature = inspect.call_method("signature", (func,), Some(&kwargs))?;
    let empty = inspect.getattr("Parameter")?.getattr("empty")?;
    let kind_var_positional = inspect.getattr("Parameter")?.getattr("VAR_POSITIONAL")?;
    let kind_var_keyword = inspect.getattr("Parameter")?.getattr("VAR_KEYWORD")?;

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
        if let Some((_, Source::Annotations { node, layer, all })) =
            bindings.iter().find(|(n, _)| *n == pname)
        {
            let g = global();
            let of = node.get();
            let found = g.graph.node(of.id).filter(|_| of.epoch == g.epoch);
            let Some(found) = found else {
                return Err(stale(&pname));
            };
            let batch = found.image.as_ref().is_some_and(|i| i.batch.is_some());
            let class = g.layers.get(of.id.0).and_then(|l| l.get(*layer));
            let class = class.map(|c| c.class.clone_ref(py));
            drop(g);
            if let Some(class) = class {
                check_annotated_input(&name, &pname, &annotation, class.bind(py), batch, *all)?;
            }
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
                        | Source::Query(_)
                        | Source::Annotations { .. }
                        | Source::Setter(_)
                        | Source::Progress
                        | Source::Cancel
                )
            );
        // The worker translates what a setter is given by the values of its
        // parameter.
        let set = match bound {
            Some(Source::Setter(target)) => Some(target.choice(py)),
            _ => None,
        };
        // Functions of plexure's, whatever the annotation says.
        let given = matches!(bound, Some(Source::Progress | Source::Cancel));
        let (fed, choice) = match parameter {
            Some((fed, choice)) => (Some(fed), choice),
            None => match set {
                Some(choice) => (None, choice),
                None if given => (None, None),
                None => (None, Choice::of(&annotation)?),
            },
        };
        let fillable = choice.is_some()
            || ValueType::from_annotation(fed.as_deref().unwrap_or(&ty)).is_some();
        let default = param.getattr("default")?;
        let default = if default.is(&empty) {
            None
        } else {
            let text = match &choice {
                Some(choice) => choice.default_text(&default)?,
                None => default_text(&ty, &default),
            };
            let repr = if from_node || fillable {
                None
            } else {
                // One that cannot even be written cannot be compared.
                stable_repr(&default).unwrap_or(None)
            };
            Some(DefaultValue { text, repr })
        };
        inputs.push((pname, ty, default, choice));
    }
    let returns = signature.getattr("return_annotation")?;
    if returns.is(&inspect.getattr("Signature")?.getattr("empty")?) {
        return Err(PyTypeError::new_err(format!(
            "node `{name}` needs a return type annotation"
        )));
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
        if decorations.image.is_some() || decorations.plot.is_some() {
            return refused("cannot have `image` or `plot`");
        }
    }
    let choice = Choice::of(&returns)?.is_some();
    let displayable = defines.is_some() || choice || is_structured(&returns)?;
    // Choices can be tuples, but are single values.
    let stored_as = if choice { None } else { stored_as(&returns)? };
    let spec = decorations.image.and_then(|image| image.spec.as_ref());
    let view = view_kind(&returns, stored_as, spec.is_some())?;
    let returns = match &defines {
        Some((ty, _)) => format!("Parameter[{ty}]"),
        None => annotation_text(&returns)?,
    };
    if !decorations.select.is_empty() {
        let frames = matches!(
            stored_as,
            Some(ResultKind::Frame | ResultKind::Structured)
        );
        if browser {
            return Err(graph_error(GraphError::BrowserSelect(name)));
        }
        // Else it applies to the table of stored results.
        let stored = storage.persist && ValueType::from_annotation(&returns).is_some();
        if !frames && !stored {
            return Err(PyTypeError::new_err(format!(
                "node `{name}`: `select` needs a return annotation of a data frame or of a \
                 structured value, or `persist` and float, int, bool or str, not {returns}"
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
        if browser {
            return Err(graph_error(GraphError::BrowserSelect(name)));
        }
        if storage.persist {
            return refused("cannot have persist: callbacks cannot be stored");
        }
        if decorations.plot.is_some_and(|plot| !plot.interactive) {
            return refused("needs interactive plots: nothing can be selected in a picture");
        }
    }
    if storage.persist {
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

    let mut g = global();
    let epoch = g.epoch;
    let mut graph_inputs = Vec::new();
    let mut input_values = Vec::new();
    for (iname, ty, default, choice) in inputs {
        let (choices, values) = choice.map(|c| (c.choices, c.values)).unzip();
        input_values.push(values);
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
            Some((_, Source::Annotations { node, layer, all })) => {
                let n = node.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                if browser {
                    return Err(graph_error(GraphError::BrowserAnnotations(name)));
                }
                Binding::Annotations {
                    node: n.id,
                    layer: *layer,
                    all: *all,
                }
            }
            Some((_, Source::Query(n))) => {
                let n = n.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                if browser {
                    return Err(graph_error(GraphError::BrowserQuery(name)));
                }
                Binding::Query { node: n.id }
            }
            // Added to the graph below, like what `select` sets.
            Some((_, Source::Setter(target))) => {
                if target.place().0 != epoch {
                    return Err(stale(&iname));
                }
                Binding::Setter {
                    parameter: ParamId(usize::MAX),
                }
            }
            Some((_, Source::Progress)) => Binding::Progress,
            Some((_, Source::Cancel)) => Binding::Cancel,
            Some((_, Source::Parameter(p))) => {
                let p = p.get();
                if p.epoch != epoch {
                    return Err(stale(&iname));
                }
                // Added to the graph below, once nothing can be refused.
                Binding::Parameter {
                    parameter: p.register(py, &mut g),
                }
            }
        };
        graph_inputs.push(Input {
            name: iname,
            ty,
            binding,
            default,
            choices,
        });
    }
    // Before adding it, so that nothing is added if it is refused. Parameters not
    // in the graph yet cannot be upstream of anything.
    let selected = decorations.select.iter().copied();
    let mut existing = Vec::new();
    for (what, target) in selected.chain(setters.iter().copied()) {
        let (target_epoch, id) = target.place();
        if target_epoch != epoch {
            return Err(stale(what));
        }
        existing.extend(id);
    }
    let overlay_of = decorations.image.map_or(&[][..], |image| &image.overlays);
    let mut overlays = Vec::new();
    for overlay in overlay_of {
        let overlay = overlay.get();
        if overlay.epoch != epoch {
            return Err(stale("overlay"));
        }
        let shown = g.graph.node(overlay.id);
        if !browser && shown.is_some_and(|n| n.browser) {
            return Err(graph_error(GraphError::BrowserInput {
                node: name,
                from: overlay.name.clone(),
            }));
        }
        overlays.push(overlay.id);
    }
    let annotate = match decorations.image.filter(|image| !image.layers.is_empty()) {
        None => None,
        Some(image) => {
            let refused = |why: &str| {
                Err(PyValueError::new_err(format!("node `{name}`: {why}")))
            };
            if browser {
                return Err(graph_error(GraphError::BrowserAnnotations(name)));
            }
            if view != Some(ViewKind::Image) {
                return refused("`annotate` needs a node returning images");
            }
            let key = match &image.key {
                None => None,
                Some(entries) => Some(annotation_key(&g, &name, &graph_inputs, entries)?),
            };
            Some(AnnotateSpec {
                layers: image.layers.iter().map(|(l, _)| l.clone()).collect(),
                key,
            })
        }
    };
    let bindings_of: Vec<Binding> = graph_inputs
        .iter()
        .map(|i| i.binding)
        .chain(overlays.iter().map(|&node| Binding::Node { node }))
        .collect();
    g.graph
        .check_targets(&name, &bindings_of, &existing)
        .map_err(graph_error)?;
    if !browser
        && let Some(from) = g
            .graph
            .browser_input(graph_inputs.iter().map(|i| i.binding))
    {
        return Err(graph_error(GraphError::BrowserInput {
            node: name,
            from: from.name.clone(),
        }));
    }
    // Now that nothing can be refused.
    for (input, target) in &setters {
        let parameter = target.register(py, &mut g);
        let found = graph_inputs.iter_mut().find(|i| i.name == *input);
        if let (Some(input), Some(parameter)) = (found, parameter) {
            input.binding = Binding::Setter { parameter };
        }
    }
    let id = g
        .graph
        .add_node(name.clone(), doc, graph_inputs, returns)
        .map_err(graph_error)?;
    if browser {
        g.graph.set_browser(id).map_err(graph_error)?;
    }
    let mut selectors = Vec::new();
    for (column, target) in &decorations.select {
        let parameter = target.register(py, &mut g);
        selectors.extend(parameter.map(|parameter| Selector {
            column: (*column).to_owned(),
            parameter,
        }));
    }
    if !selectors.is_empty() {
        g.graph.set_select(id, selectors).map_err(graph_error)?;
    }
    g.graph.set_storage(id, storage);
    if let Some(kind) = stored_as {
        g.graph.set_stored_as(id, kind);
    }
    if let Some(spec) = spec {
        g.graph.set_image(id, spec.clone());
    }
    if !overlays.is_empty() {
        g.graph.set_overlays(id, overlays).map_err(graph_error)?;
    }
    if let Some(annotate) = annotate {
        g.graph.set_annotate(id, annotate);
    }
    if let Some(plot) = decorations.plot {
        g.graph.set_plot(id, plot);
    }
    if displayable {
        g.graph.set_displayable(id);
    }
    if let Some(view) = view {
        g.graph.set_view(id, view);
    }
    let parameter = defines.map(|(ty, choice)| {
        let parameter = g.graph.add_parameter(ty, Some(name.clone()));
        let values = choice.map(|choice| {
            g.graph.set_parameter_choices(parameter, choice.choices);
            choice.values
        });
        g.graph.set_parameter_source(parameter, id);
        g.parameter_values.push(values);
        parameter
    });
    g.functions.push(func.clone().unbind());
    g.input_values.push(input_values);
    let classes = decorations.image.into_iter().flat_map(|i| &i.layers);
    let classes = classes.map(|(_, class)| class.clone_ref(py)).collect();
    g.layers.push(classes);
    Ok(Node {
        id,
        epoch,
        func: func.clone().unbind(),
        name,
        parameter,
    })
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
    let choice = found.choices.clone().zip(values).map(|(choices, values)| Choice {
        choices,
        values: values.iter().map(|v| v.clone_ref(py)).collect(),
    });
    Some((found.ty.clone(), choice))
}

/// For a return annotation of `Parameter[T]`: `T` as text, and what can be chosen
/// for it. `None` for other annotations.
fn returned_parameter(
    node: &str,
    returns: &Bound<'_, PyAny>,
) -> PyResult<Option<(String, Option<Choice>)>> {
    let py = returns.py();
    let typing = py.import("typing")?;
    let class = py.get_type::<Parameter>();
    let refused = || {
        Err(PyTypeError::new_err(format!(
            "node `{node}`: to return a parameter, annotate it with Parameter[T], T being \
             float, int, bool, str, an enum, a flag or a Literal"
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
    Ok(Some((ty, choice)))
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
#[pyo3(signature = (*, browser=false, cache=false, cache_size=None, persist=None, version=None, confirm=false, lazy=false))]
fn node(
    browser: bool,
    cache: bool,
    cache_size: Option<&Bound<'_, PyAny>>,
    persist: Option<&Bound<'_, PyAny>>,
    version: Option<String>,
    confirm: bool,
    lazy: bool,
) -> PyResult<NodeDecorator> {
    let persist_mode = persist_mode(persist)?;
    let persist = persist_mode.is_some();
    if version.as_deref() == Some("") {
        return Err(PyValueError::new_err("version must not be empty"));
    }
    if persist && version.is_none() {
        return Err(PyValueError::new_err("persist needs a version"));
    }
    if persist && browser {
        return Err(PyValueError::new_err(
            "persist cannot be used with browser=True",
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
        confirm,
        lazy,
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
        g.graph = Graph::new();
        g.epoch += 1;
        (
            std::mem::take(&mut g.functions),
            std::mem::take(&mut g.parameter_values),
            std::mem::take(&mut g.input_values),
            std::mem::take(&mut g.layers),
        )
    };
    // Dropped without the lock: finalizers may call back into plexure.
    drop(held);
}

/// The node functions of the global graph, for the worker.
#[pyfunction]
fn node_functions(py: Python<'_>) -> Vec<Py<PyAny>> {
    global().functions.iter().map(|f| f.clone_ref(py)).collect()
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

/// For every node, how the worker makes the annotations of its inputs bound to
/// some, by input name: the class, `None` or `(name, class)` of the shape of a
/// model, and per other field `(name, choices or None, multiple)`.
#[pyfunction]
fn node_annotations(py: Python<'_>) -> PyResult<Vec<Bound<'_, PyDict>>> {
    let g = global();
    g.graph
        .nodes
        .iter()
        .map(|node| {
            let inputs = PyDict::new(py);
            for input in &node.inputs {
                let Binding::Annotations {
                    node: of, layer, ..
                } = input.binding
                else {
                    continue;
                };
                let class = g.layers.get(of.0).and_then(|l| l.get(layer));
                let declared = g.graph.node(of).and_then(|n| n.annotate.as_ref());
                let declared = declared.and_then(|a| a.layers.get(layer));
                let (Some(class), Some(declared)) = (class, declared) else {
                    continue;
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
                    .map(|(name, class)| (name, class.clone_ref(py)));
                let info = (class.class.clone_ref(py), shape, fields);
                inputs.set_item(&input.name, info)?;
            }
            Ok(inputs)
        })
        .collect()
}

#[pymodule]
fn _plexure(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(node, m)?)?;
    m.add_function(wrap_pyfunction!(query, m)?)?;
    m.add_function(wrap_pyfunction!(annotations, m)?)?;
    m.add_class::<Annotations>()?;
    m.add_class::<Query>()?;
    m.add_function(wrap_pyfunction!(bind, m)?)?;
    m.add_function(wrap_pyfunction!(select, m)?)?;
    m.add_function(wrap_pyfunction!(setter, m)?)?;
    m.add_class::<Setter>()?;
    m.add_function(wrap_pyfunction!(progress, m)?)?;
    m.add_class::<Progress>()?;
    m.add_function(wrap_pyfunction!(cancel, m)?)?;
    m.add_class::<Cancel>()?;
    m.add_function(wrap_pyfunction!(image, m)?)?;
    m.add_function(wrap_pyfunction!(_is_color, m)?)?;
    m.add_function(wrap_pyfunction!(plot, m)?)?;
    m.add_function(wrap_pyfunction!(graph_json, m)?)?;
    m.add_function(wrap_pyfunction!(clear_graph, m)?)?;
    m.add_function(wrap_pyfunction!(node_functions, m)?)?;
    m.add_function(wrap_pyfunction!(node_choices, m)?)?;
    m.add_function(wrap_pyfunction!(node_annotations, m)?)?;
    m.add_class::<Node>()?;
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
