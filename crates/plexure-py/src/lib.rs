//! Python bindings (module `plexure._plexure`). Thin wrappers around `plexure-core`.
//!
//! `node`, `bind`, `image`, `plot` and `Parameter` build up the *global* compute graph, which lives
//! in this module and is exposed to Python as a JSON document (`graph_json`).

use plexure_core::table::DATAFRAME;
use plexure_core::{
    Binding, Choices, DbMode, DefaultValue, FIGURE, Graph, GraphError, ImageSpec, Input, NodeId,
    PIL_IMAGE, PLOTNINE, ParamId, PlotSettings, ResultKind,
    Storage, ValueType,
};
use plexure_core::database::check_mode;
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyBytes, PyDict, PyFloat, PyInt, PyList, PyString, PyTuple, PyType};
use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard};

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
    Ok(text.replace("__plexure__.", ""))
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

/// What results annotated like this are stored as by `db` nodes, beyond the
/// primitive types: data frames, numpy arrays, PIL images and what is
/// structured.
fn stored_as(annotation: &Bound<'_, PyAny>) -> PyResult<Option<ResultKind>> {
    let py = annotation.py();
    match annotation_text(annotation)?.as_str() {
        DATAFRAME => return Ok(Some(ResultKind::Frame)),
        PIL_IMAGE => return Ok(Some(ResultKind::Picture)),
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

/// The `db` argument of `node`: `bool`, `"file"`, `"inline"` or `"compress"`;
/// `None` if nothing is to be kept.
fn db_mode(db: Option<&Bound<'_, PyAny>>) -> PyResult<Option<DbMode>> {
    const WRONG: &str = "db must be True, False, \"file\", \"inline\" or \"compress\"";
    let Some(db) = db else {
        return Ok(None);
    };
    if let Ok(db) = db.cast::<PyBool>() {
        return Ok(db.is_true().then_some(DbMode::Auto));
    }
    let Ok(text) = db.cast::<PyString>() else {
        return Err(PyTypeError::new_err(WRONG));
    };
    match text.to_str()? {
        "file" => Ok(Some(DbMode::File)),
        "inline" => Ok(Some(DbMode::Inline)),
        "compress" => Ok(Some(DbMode::Compress)),
        _ => Err(PyValueError::new_err(WRONG)),
    }
}

/// An explicitly defined parameter, which can be bound to inputs of several nodes.
/// All of them then see the same value.
#[pyclass(module = "plexure", frozen)]
struct Parameter {
    id: ParamId,
    epoch: u64,
    #[pyo3(get)]
    name: Option<String>,
    ty: String,
}

#[pymethods]
impl Parameter {
    #[new]
    #[pyo3(signature = (ty, name=None))]
    fn new(ty: &Bound<'_, PyAny>, name: Option<String>) -> PyResult<Self> {
        let choice = Choice::of(ty)?;
        let ty = annotation_text(ty)?;
        let mut g = global();
        let id = g.graph.add_parameter(ty.clone(), name.clone());
        let values = choice.map(|choice| {
            g.graph.set_parameter_choices(id, choice.choices);
            choice.values
        });
        g.parameter_values.push(values);
        Ok(Self {
            id,
            epoch: g.epoch,
            name,
            ty,
        })
    }

    /// The parameter's type, as text.
    #[getter]
    #[pyo3(name = "type")]
    fn type_text(&self) -> &str {
        &self.ty
    }

    fn __repr__(&self) -> String {
        match &self.name {
            Some(name) => format!("Parameter({}, name={name:?})", self.ty),
            None => format!("Parameter({})", self.ty),
        }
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

/// Binds an input to all results the database has of a `db` node, as a Polars data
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
    if !stored.storage.db {
        return refused("only nodes with `db` can be queried");
    }
    if ValueType::from_annotation(&stored.returns).is_none() {
        return refused("only nodes returning float, int, bool or str can be queried");
    }
    Ok(Query {
        node: node.clone().unbind(),
    })
}

/// What a bind decoration binds an input to.
enum Source {
    Node(Py<Node>),
    Query(Py<Node>),
    Parameter(Py<Parameter>),
}

impl Source {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        match self {
            Self::Node(n) => Self::Node(n.clone_ref(py)),
            Self::Query(n) => Self::Query(n.clone_ref(py)),
            Self::Parameter(p) => Self::Parameter(p.clone_ref(py)),
        }
    }
}

/// A function with `bind`, `image` or `plot` decorations applied, waiting for `node`.
#[pyclass(module = "plexure", frozen)]
struct BoundFunction {
    func: Py<PyAny>,
    bindings: Vec<(String, Source)>,
    image: Option<ImageSpec>,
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
                image: bound.image.clone(),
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

/// The decorator returned by `image(...)`.
#[pyclass(module = "plexure", frozen)]
struct ImageDecorator {
    spec: ImageSpec,
}

#[pymethods]
impl ImageDecorator {
    fn __call__(&self, target: &Bound<'_, PyAny>) -> PyResult<BoundFunction> {
        let mut function = BoundFunction::from_target(target, "image")?;
        if function.image.replace(self.spec.clone()).is_some() {
            return Err(PyValueError::new_err("`image` is applied more than once"));
        }
        Ok(function)
    }
}

/// Shows the arrays the decorated node returns as images, e.g.
/// `@image(dims="BxHxWx3", vmin=0, vmax=255)`. Apply it below `@node()`.
#[pyfunction]
#[pyo3(signature = (dims, vmin=None, vmax=None))]
fn image(dims: &str, vmin: Option<f64>, vmax: Option<f64>) -> PyResult<ImageDecorator> {
    let spec = ImageSpec::new(dims, vmin, vmax).map_err(PyValueError::new_err)?;
    Ok(ImageDecorator { spec })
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
        } else {
            return Err(PyTypeError::new_err(format!(
                "input `{name}` can only be bound to a node, a Parameter or a query, not {}",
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
    let _ = py;
    Ok(Bind { bindings: out })
}

/// The decorator returned by `node()`.
#[pyclass(module = "plexure", frozen)]
struct NodeDecorator {
    pyodide: bool,
    storage: Storage,
}

#[pymethods]
impl NodeDecorator {
    fn __call__(&self, py: Python<'_>, target: &Bound<'_, PyAny>) -> PyResult<Node> {
        if target.is_instance_of::<Node>() {
            return Err(PyTypeError::new_err("this function is already a node"));
        }
        let (func, bindings, image, plot) = match target.cast::<BoundFunction>() {
            Ok(bound) => {
                let bound = bound.get();
                (
                    bound.func.bind(py).clone(),
                    bound
                        .bindings
                        .iter()
                        .map(|(n, s)| (n.as_str(), s))
                        .collect::<Vec<_>>(),
                    bound.image.clone(),
                    bound.plot,
                )
            }
            Err(_) => (target.clone(), Vec::new(), None, None),
        };
        if !func.is_callable() {
            return Err(PyTypeError::new_err("`node` can only decorate a function"));
        }
        let decorations = Decorations { image, plot };
        let storage = self.storage.clone();
        register(py, &func, &bindings, decorations, self.pyodide, storage)
    }
}

/// How the results of a node are to be shown.
struct Decorations {
    image: Option<ImageSpec>,
    plot: Option<PlotSettings>,
}

/// Inspects `func` and adds it to the global graph.
fn register(
    py: Python<'_>,
    func: &Bound<'_, PyAny>,
    bindings: &[(&str, &Source)],
    decorations: Decorations,
    pyodide: bool,
    storage: Storage,
) -> PyResult<Node> {
    let name: String = func
        .getattr("__name__")
        .and_then(|n| n.extract())
        .unwrap_or_else(|_| "<callable>".into());
    let doc: Option<String> = func.getattr("__doc__").ok().and_then(|d| d.extract().ok());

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
        // Of an explicit parameter, its type says what can be chosen.
        let parameter = bindings.iter().find_map(|(n, source)| match source {
            Source::Parameter(p) if *n == pname => Some(p.get()),
            _ => None,
        });
        let choice = match parameter {
            Some(p) => parameter_choice(py, p),
            None => Choice::of(&annotation)?,
        };
        // Whether a node feeds it, and else whether a value can be given.
        let from_node = bindings
            .iter()
            .any(|(n, source)| {
                *n == pname && matches!(source, Source::Node(_) | Source::Query(_))
            });
        let fillable = match parameter {
            Some(p) => choice.is_some() || ValueType::from_annotation(&p.ty).is_some(),
            None => choice.is_some() || ValueType::from_annotation(&ty).is_some(),
        };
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
    let choice = Choice::of(&returns)?.is_some();
    let displayable = choice || is_structured(&returns)?;
    // Choices can be tuples, but are single values.
    let stored_as = if choice { None } else { stored_as(&returns)? };
    let returns = annotation_text(&returns)?;
    if storage.db {
        let image = decorations.image.is_some();
        check_mode(&returns, stored_as, image, storage.db_mode)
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
                Binding::Node { node: n.id }
            }
            Some((_, Source::Query(n))) => {
                let n = n.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                if pyodide {
                    return Err(graph_error(GraphError::BrowserQuery(name)));
                }
                Binding::Query { node: n.id }
            }
            Some((_, Source::Parameter(p))) => {
                let p = p.get();
                if p.epoch != epoch {
                    return Err(stale(&iname));
                }
                Binding::Parameter { parameter: p.id }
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
    // Before adding it, so that nothing is added if it is refused.
    if !pyodide
        && let Some(from) = g
            .graph
            .browser_input(graph_inputs.iter().map(|i| i.binding))
    {
        return Err(graph_error(GraphError::BrowserInput {
            node: name,
            from: from.name.clone(),
        }));
    }
    let id = g
        .graph
        .add_node(name.clone(), doc, graph_inputs, returns)
        .map_err(graph_error)?;
    if pyodide {
        g.graph.set_pyodide(id).map_err(graph_error)?;
    }
    g.graph.set_storage(id, storage);
    if let Some(kind) = stored_as {
        g.graph.set_stored_as(id, kind);
    }
    if let Some(image) = decorations.image {
        g.graph.set_image(id, image);
    }
    if let Some(plot) = decorations.plot {
        g.graph.set_plot(id, plot);
    }
    if displayable {
        g.graph.set_displayable(id);
    }
    g.functions.push(func.clone().unbind());
    g.input_values.push(input_values);
    Ok(Node {
        id,
        epoch,
        func: func.clone().unbind(),
        name,
    })
}

/// What can be chosen for a parameter, if it is one with choices.
fn parameter_choice(py: Python<'_>, parameter: &Parameter) -> Option<Choice> {
    let g = global();
    // From before `clear_graph`: reported when binding to it.
    if parameter.epoch != g.epoch {
        return None;
    }
    let choices = g.graph.parameter(parameter.id)?.choices.clone()?;
    let values = g.parameter_values.get(parameter.id.0)?.as_ref()?;
    Some(Choice {
        choices,
        values: values.iter().map(|v| v.clone_ref(py)).collect(),
    })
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
/// `pyodide=True` the web UI computes it in the browser. With `cache=True` every
/// result (or the `cache_size` last used) is kept in memory, and with `db` every
/// result is kept in a database, for which the `version` is needed.
#[pyfunction]
#[pyo3(signature = (*, pyodide=false, cache=false, cache_size=None, db=None, version=None))]
fn node(
    pyodide: bool,
    cache: bool,
    cache_size: Option<&Bound<'_, PyAny>>,
    db: Option<&Bound<'_, PyAny>>,
    version: Option<String>,
) -> PyResult<NodeDecorator> {
    let db_mode = db_mode(db)?;
    let db = db_mode.is_some();
    if version.as_deref() == Some("") {
        return Err(PyValueError::new_err("version must not be empty"));
    }
    if db && version.is_none() {
        return Err(PyValueError::new_err("db needs a version"));
    }
    if db && pyodide {
        return Err(PyValueError::new_err(
            "db cannot be used with pyodide=True",
        ));
    }
    let cache_size = self::cache_size(cache_size)?;
    if cache_size.is_some() && !cache {
        return Err(PyValueError::new_err("cache_size needs cache=True"));
    }
    let storage = Storage {
        cache,
        cache_size,
        db,
        db_mode: db_mode.unwrap_or_default(),
        version,
    };
    Ok(NodeDecorator { pyodide, storage })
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

#[pymodule]
fn _plexure(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(node, m)?)?;
    m.add_function(wrap_pyfunction!(query, m)?)?;
    m.add_class::<Query>()?;
    m.add_function(wrap_pyfunction!(bind, m)?)?;
    m.add_function(wrap_pyfunction!(image, m)?)?;
    m.add_function(wrap_pyfunction!(plot, m)?)?;
    m.add_function(wrap_pyfunction!(graph_json, m)?)?;
    m.add_function(wrap_pyfunction!(clear_graph, m)?)?;
    m.add_function(wrap_pyfunction!(node_functions, m)?)?;
    m.add_function(wrap_pyfunction!(node_choices, m)?)?;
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
