//! Python bindings (module `plexure._plexure`). Thin wrappers around `plexure-core`.
//!
//! `node`, `bind`, `image` and `Parameter` build up the *global* compute graph, which lives
//! in this module and is exposed to Python as a JSON document (`graph_json`).

use plexure_core::table::DATAFRAME;
use plexure_core::{
    Binding, DefaultValue, Graph, GraphError, ImageSpec, Input, NodeId, PIL_IMAGE, ParamId,
    ValueType,
};
use pyo3::exceptions::{PyTypeError, PyValueError};
use pyo3::prelude::*;
use pyo3::types::{PyBool, PyDict, PyFloat, PyInt, PyList, PyTuple, PyType};
use std::sync::{Mutex, MutexGuard};

/// The global compute graph. `epoch` changes on `clear_graph`, so that objects
/// created before are recognised as stale instead of aliasing new ones.
struct Global {
    graph: Graph,
    /// The node functions, indexed like the graph's nodes.
    functions: Vec<Py<PyAny>>,
    epoch: u64,
}

static GLOBAL: Mutex<Global> = Mutex::new(Global {
    graph: Graph {
        nodes: Vec::new(),
        parameters: Vec::new(),
    },
    functions: Vec::new(),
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
        // Told apart from other libraries' data frames and images.
        if name == "DataFrame" || name == "Image" {
            let module: String = obj.getattr("__module__")?.extract()?;
            match (name.as_str(), module.split('.').next()) {
                ("DataFrame", Some("polars")) => return Ok(DATAFRAME.into()),
                ("Image", Some("PIL")) => return Ok(PIL_IMAGE.into()),
                _ => {}
            }
        }
        return Ok(name);
    }
    let text: String = obj.str()?.extract()?;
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
        let ty = annotation_text(ty)?;
        let mut g = global();
        let id = g.graph.add_parameter(ty.clone(), name.clone());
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

/// What a bind decoration binds an input to.
enum Source {
    Node(Py<Node>),
    Parameter(Py<Parameter>),
}

impl Source {
    fn clone_ref(&self, py: Python<'_>) -> Self {
        match self {
            Self::Node(n) => Self::Node(n.clone_ref(py)),
            Self::Parameter(p) => Self::Parameter(p.clone_ref(py)),
        }
    }
}

/// A function with `bind` or `image` decorations applied, waiting for `node`.
#[pyclass(module = "plexure", frozen)]
struct BoundFunction {
    func: Py<PyAny>,
    bindings: Vec<(String, Source)>,
    image: Option<ImageSpec>,
}

impl BoundFunction {
    /// What `decorator` (`bind` or `image`) has to add to: `target` with the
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
        } else {
            return Err(PyTypeError::new_err(format!(
                "input `{name}` can only be bound to a node or a Parameter, not {}",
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
struct NodeDecorator;

#[pymethods]
impl NodeDecorator {
    fn __call__(&self, py: Python<'_>, target: &Bound<'_, PyAny>) -> PyResult<Node> {
        if target.is_instance_of::<Node>() {
            return Err(PyTypeError::new_err("this function is already a node"));
        }
        let (func, bindings, image) = match target.cast::<BoundFunction>() {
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
                )
            }
            Err(_) => (target.clone(), Vec::new(), None),
        };
        if !func.is_callable() {
            return Err(PyTypeError::new_err("`node` can only decorate a function"));
        }
        register(py, &func, &bindings, image)
    }
}

/// Inspects `func` and adds it to the global graph.
fn register(
    py: Python<'_>,
    func: &Bound<'_, PyAny>,
    bindings: &[(&str, &Source)],
    image: Option<ImageSpec>,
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
        let default = param.getattr("default")?;
        let default = (!default.is(&empty)).then(|| DefaultValue {
            text: default_text(&ty, &default),
        });
        inputs.push((pname, ty, default));
    }
    let returns = signature.getattr("return_annotation")?;
    if returns.is(&inspect.getattr("Signature")?.getattr("empty")?) {
        return Err(PyTypeError::new_err(format!(
            "node `{name}` needs a return type annotation"
        )));
    }
    let displayable = is_structured(&returns)?;
    let returns = annotation_text(&returns)?;

    for (bound_name, _) in bindings {
        if !inputs.iter().any(|(n, _, _)| n == bound_name) {
            return Err(PyTypeError::new_err(format!(
                "node `{name}` has no parameter `{bound_name}` to bind"
            )));
        }
    }

    let mut g = global();
    let epoch = g.epoch;
    let mut graph_inputs = Vec::new();
    for (iname, ty, default) in inputs {
        let binding = match bindings.iter().find(|(n, _)| *n == iname) {
            None => Binding::Implicit,
            Some((_, Source::Node(n))) => {
                let n = n.get();
                if n.epoch != epoch {
                    return Err(stale(&iname));
                }
                Binding::Node { node: n.id }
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
        });
    }
    let id = g
        .graph
        .add_node(name.clone(), doc, graph_inputs, returns)
        .map_err(graph_error)?;
    if let Some(image) = image {
        g.graph.set_image(id, image);
    }
    if displayable {
        g.graph.set_displayable(id);
    }
    g.functions.push(func.clone().unbind());
    Ok(Node {
        id,
        epoch,
        func: func.clone().unbind(),
        name,
    })
}

fn stale(input: &str) -> PyErr {
    PyValueError::new_err(format!(
        "input `{input}` is bound to an object from before `clear_graph()` was called"
    ))
}

/// Decorator that turns a function into a node of the global compute graph.
#[pyfunction]
fn node() -> NodeDecorator {
    NodeDecorator
}

/// The global compute graph as a JSON document.
#[pyfunction]
fn graph_json() -> String {
    global().graph.to_json()
}

/// Removes all nodes and parameters from the global compute graph.
#[pyfunction]
fn clear_graph() {
    let functions = {
        let mut g = global();
        g.graph = Graph::new();
        g.epoch += 1;
        std::mem::take(&mut g.functions)
    };
    // Dropped without the lock: finalizers may call back into plexure.
    drop(functions);
}

/// The node functions of the global graph, for the worker.
#[pyfunction]
fn node_functions(py: Python<'_>) -> Vec<Py<PyAny>> {
    global().functions.iter().map(|f| f.clone_ref(py)).collect()
}

#[pymodule]
fn _plexure(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_function(wrap_pyfunction!(version, m)?)?;
    m.add_function(wrap_pyfunction!(add, m)?)?;
    m.add_function(wrap_pyfunction!(node, m)?)?;
    m.add_function(wrap_pyfunction!(bind, m)?)?;
    m.add_function(wrap_pyfunction!(image, m)?)?;
    m.add_function(wrap_pyfunction!(graph_json, m)?)?;
    m.add_function(wrap_pyfunction!(clear_graph, m)?)?;
    m.add_function(wrap_pyfunction!(node_functions, m)?)?;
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
