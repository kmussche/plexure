//! Libraries of nodes, and using a node again (`with_inputs`).
//!
//! A node of a file which called `library()` is only a *declaration*: what its
//! decorators said. `with_inputs` makes a node of the graph of it, and of the
//! declarations it takes something from, by replacing in each what refers to a
//! declaration with the node made of that, and registering the result like any
//! other node.

use super::*;
use std::sync::atomic::{AtomicUsize, Ordering as Atomic};

/// What a node was decorated with, to make nodes of the graph of.
pub(crate) struct Declaration {
    /// The same for the declarations derived from one by `with_inputs`.
    pub(crate) origin: usize,
    /// The function, what its inputs are bound to and how it is shown.
    pub(crate) bound: BoundFunction,
    pub(crate) settings: NodeDecorator,
    /// The module whose nodes may be bound to it as it is.
    module: String,
    /// The name of its node, if not that of the function (in a library, with
    /// the module before it).
    name: Option<String>,
    /// The names of the function's parameters.
    inputs: Vec<String>,
    /// What it says of a parameter it returns: the type, what can be chosen,
    /// and whether it may be unused.
    pub(crate) defines: Option<(String, Option<Choice>, bool)>,
    /// What a conditional binding can be decided by, if it returns that.
    pub(crate) decider: Option<(String, Option<Choice>)>,
    /// Of the node being made: which node each declaration a table of metadata
    /// is kept by has become (the classes keep the declarations).
    pub(crate) made: Vec<(Py<Node>, Py<Node>)>,
}

impl Declaration {
    /// Whether it is of a library, also once it is in the graph.
    fn of_a_library(&self) -> bool {
        !self.module.is_empty()
    }
}

/// A node made of a declaration of a library, to be shared with the other uses
/// which take the same.
pub(crate) struct Instance {
    origin: usize,
    /// What it takes (see [`describe`]).
    key: Vec<String>,
    node: Py<Node>,
    /// Whether `with_inputs` named it, or it only came with what it did.
    used: bool,
}

/// One input given to `with_inputs`.
struct Connection {
    input: String,
    source: Source,
    applied: Option<Applied>,
}

fn next_origin() -> usize {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    NEXT.fetch_add(1, Atomic::Relaxed)
}

fn function_name(py: Python<'_>, func: &Py<PyAny>) -> String {
    let name = func.bind(py).getattr("__name__");
    name.and_then(|n| n.extract())
        .unwrap_or_else(|_| "<callable>".into())
}

/// The module of `func`, as it names itself.
fn module_of(py: Python<'_>, func: &Py<PyAny>) -> String {
    let name = func.bind(py).getattr("__module__");
    name.and_then(|n| n.extract())
        .unwrap_or_else(|_| "?".into())
}

const MARK: &str = "__plexure_library__";

/// Whether `func` is of a library.
pub(crate) fn of_library(func: &Bound<'_, PyAny>) -> bool {
    let marked = func
        .getattr("__globals__")
        .and_then(|g| g.call_method1("get", (MARK,)))
        .and_then(|m| m.is_truthy());
    marked.unwrap_or(false)
}

/// The Python frame which called into Plexure.
fn caller(py: Python<'_>) -> PyResult<Bound<'_, PyAny>> {
    py.import("sys")?.call_method1("_getframe", (0,))
}

fn at_module_level(frame: &Bound<'_, PyAny>) -> PyResult<bool> {
    let name = frame.getattr("f_code")?.getattr("co_name")?;
    Ok(name.extract::<String>()? == "<module>")
}

/// Says that the file calling it is a library of nodes: its `@node()` functions
/// are only in the graph where `with_inputs` uses them, and it is not opened by
/// itself. Call it before the first node of the file.
#[pyfunction]
pub(crate) fn library(py: Python<'_>) -> PyResult<()> {
    let frame = caller(py)?;
    if !at_module_level(&frame)? {
        return Err(PyValueError::new_err(
            "`library()` is called at the top level of a file, not in a function",
        ));
    }
    let globals = frame.getattr("f_globals")?;
    let functions: Vec<Py<PyAny>> = global().functions.iter().map(|f| f.clone_ref(py)).collect();
    let made = functions.iter().find(|f| {
        let found = f.bind(py).getattr("__globals__");
        found.is_ok_and(|g| g.is(&globals))
    });
    if let Some(made) = made {
        return Err(PyValueError::new_err(format!(
            "call `plexure.library()` before the first node of the file: `{}` is a node \
             already",
            function_name(py, made)
        )));
    }
    globals.set_item(MARK, true)
}

/// Declares the node of a library.
pub(crate) fn declare(
    py: Python<'_>,
    bound: BoundFunction,
    settings: &NodeDecorator,
) -> PyResult<Node> {
    let func = bound.func.bind(py).clone();
    let module = module_of(py, &bound.func);
    let name = format!("{module}.{}", function_name(py, &bound.func));
    let inspect = py.import("inspect")?;
    let kwargs = PyDict::new(py);
    kwargs.set_item("eval_str", true)?;
    let signature = inspect.call_method("signature", (&func,), Some(&kwargs))?;
    let mut inputs = Vec::new();
    for input in signature.getattr("parameters")?.try_iter()? {
        inputs.push(input?.extract::<String>()?);
    }
    for (bound_name, _) in &bound.bindings {
        if !inputs.contains(bound_name) {
            return Err(PyTypeError::new_err(format!(
                "node `{name}` has no parameter `{bound_name}` to bind"
            )));
        }
    }
    let returns = signature.getattr("return_annotation")?;
    let (mut defines, mut decider) = (None, None);
    if !returns.is(&inspect.getattr("Signature")?.getattr("empty")?) {
        match returned_parameter(&name, &returns)? {
            Some(d) => defines = Some((d.ty, d.choice, d.optional)),
            None => decider = decider_of(&returns)?.map(|d| (d.ty, d.choice)),
        }
    }
    let declaration = Declaration {
        origin: next_origin(),
        bound,
        settings: settings.clone(),
        module: module.clone(),
        name: None,
        inputs,
        defines,
        decider,
        made: Vec::new(),
    };
    for node in references(py, &declaration.bound)? {
        let other = node.get();
        if other.library && other.declared.module != module {
            return Err(refuse_library(&other.name));
        }
    }
    Ok(Node::declaration(py, declaration, name))
}

/// The names of the parameters of `func`.
fn parameter_names(py: Python<'_>, func: &Py<PyAny>) -> PyResult<Vec<String>> {
    let signature = py.import("inspect")?.call_method1("signature", (func,))?;
    let parameters = signature.getattr("parameters")?.try_iter()?;
    parameters.map(|name| name?.extract()).collect()
}

/// What a node of the graph is made from.
pub(crate) fn declaration(
    py: Python<'_>,
    bound: BoundFunction,
    settings: &NodeDecorator,
) -> PyResult<Declaration> {
    let inputs = parameter_names(py, &bound.func)?;
    Ok(Declaration {
        origin: next_origin(),
        bound,
        settings: settings.clone(),
        module: String::new(),
        name: None,
        inputs,
        defines: None,
        decider: None,
        made: Vec::new(),
    })
}

pub(crate) fn refuse_library(name: &str) -> PyErr {
    PyValueError::new_err(format!(
        "`{name}` is a node of a library: use `{name}.with_inputs(...)`"
    ))
}

/// The nodes `bound` refers to: what its inputs are bound to, what it sets,
/// what is drawn on its images and what its tables of metadata are kept by.
pub(crate) fn references(py: Python<'_>, bound: &BoundFunction) -> PyResult<Vec<Py<Node>>> {
    let mut found = Vec::new();
    let mut add = |node: &Py<Node>| found.push(node.clone_ref(py));
    let mut classes: Vec<Py<PyAny>> = Vec::new();
    for (_, source) in &bound.bindings {
        match source {
            Source::Node(node) | Source::Query { node, .. } => add(node),
            Source::Override(o) => add(&o.get().node),
            Source::Setter(Target::Node(node)) => add(node),
            Source::Table { class, .. } => classes.push(class.clone_ref(py)),
            Source::Conditional(c) => {
                let c = c.get();
                if let Some(Condition::Result(node) | Condition::Target(Target::Node(node))) =
                    &c.condition
                {
                    add(node);
                }
                for (_, branch) in &c.branches {
                    match branch {
                        BranchOf::Node(node) | BranchOf::Parameter(Target::Node(node)) => {
                            add(node);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    for (_, target) in &bound.select {
        if let Target::Node(node) = target {
            add(node);
        }
    }
    if let Some(image) = &bound.image {
        image.overlays.iter().for_each(&mut add);
        classes.extend(image.tables.iter().map(|t| t.clone_ref(py)));
    }
    for class in classes {
        for key in listed(&class.bind(py).getattr("__plexure_keys__")?)? {
            if let Ok(node) = key.cast::<Node>() {
                add(node.as_unbound());
            }
        }
    }
    Ok(found)
}

/// `bound` with the nodes it refers to replaced as `map` says.
fn replaced(
    py: Python<'_>,
    bound: &BoundFunction,
    map: &dyn Fn(&Py<Node>) -> Py<Node>,
) -> PyResult<BoundFunction> {
    let target = |t: &Target| match t {
        Target::Node(n) => Target::Node(map(n)),
        Target::Parameter(p) => Target::Parameter(p.clone_ref(py)),
    };
    let mut bindings = Vec::new();
    for (name, source) in &bound.bindings {
        let source = match source {
            Source::Node(n) => Source::Node(map(n)),
            Source::Query { node, what } => Source::Query {
                node: map(node),
                what: *what,
            },
            Source::Setter(t) => Source::Setter(target(t)),
            Source::Override(o) => {
                let o = o.get();
                let values = o.values.iter().map(|(n, v)| (n.clone(), v.clone_ref(py)));
                let new = Override {
                    node: map(&o.node),
                    values: values.collect(),
                };
                Source::Override(Py::new(py, new)?)
            }
            Source::Conditional(c) => {
                let c = c.get();
                let condition = c.condition.as_ref().map(|c| match c {
                    Condition::Target(t) => Condition::Target(target(t)),
                    Condition::Result(n) => Condition::Result(map(n)),
                });
                let branches = c.branches.iter().map(|(label, branch)| {
                    let branch = match branch {
                        BranchOf::Node(n) => BranchOf::Node(map(n)),
                        BranchOf::Parameter(t) => BranchOf::Parameter(target(t)),
                        BranchOf::Constant => BranchOf::Constant,
                    };
                    (label.clone(), branch)
                });
                let new = ConditionalSource {
                    condition,
                    branches: branches.collect(),
                    values: c.values.iter().map(|v| v.clone_ref(py)).collect(),
                    gaps: c.gaps,
                };
                Source::Conditional(Py::new(py, new)?)
            }
            other => other.clone_ref(py),
        };
        bindings.push((name.clone(), source));
    }
    let image = bound.image.as_ref().map(|image| {
        let mut image = image.clone_ref(py);
        image.overlays = image.overlays.iter().map(map).collect();
        image
    });
    Ok(BoundFunction {
        func: bound.func.clone_ref(py),
        bindings,
        transforms: (bound.transforms.iter())
            .map(|(n, a)| (n.clone(), a.clone_ref(py)))
            .collect(),
        select: (bound.select.iter())
            .map(|(n, t)| (n.clone(), target(t)))
            .collect(),
        image,
        plot: bound.plot,
        plugin_view: bound.plugin_view,
    })
}

/// The declarations of libraries `node` takes something from, each after what
/// it takes from, and `node` last.
fn closure(py: Python<'_>, node: &Py<Node>) -> PyResult<Vec<Py<Node>>> {
    let mut found: Vec<Py<Node>> = Vec::new();
    // Declarations refer only to earlier ones, so this ends.
    fn visit(py: Python<'_>, node: &Py<Node>, found: &mut Vec<Py<Node>>) -> PyResult<()> {
        if found.iter().any(|f| f.is(node)) {
            return Ok(());
        }
        for other in references(py, &node.get().declared.bound)? {
            if other.get().library {
                visit(py, &other, found)?;
            }
        }
        found.push(node.clone_ref(py));
        Ok(())
    }
    visit(py, node, &mut found)?;
    Ok(found)
}

/// Whether `input` of `declared` waits to be connected.
fn open(declared: &Declaration, input: &str) -> bool {
    let mut bindings = declared.bound.bindings.iter();
    bindings.any(|(n, s)| n == input && matches!(s, Source::Unconnected))
}

/// The declaration of `target`, and those it takes from, with `connections`
/// made: each is of the target's input of that name, and of every input of that
/// name upstream which is to be connected (`plexure.Input()`).
fn connect(
    py: Python<'_>,
    target: &Py<Node>,
    connections: &[Connection],
    name: Option<String>,
    module: Option<String>,
) -> PyResult<Py<Node>> {
    let all = closure(py, target)?;
    let own = &target.get().declared;
    for connection in connections {
        let input = &connection.input;
        if !own.inputs.contains(input)
            && !all.iter().any(|n| open(&n.get().declared, input))
        {
            let mut known = own.inputs.clone();
            for node in &all {
                let declared = &node.get().declared;
                let upstream = declared.inputs.iter().filter(|i| open(declared, i));
                known.extend(upstream.filter(|i| !own.inputs.contains(i)).cloned());
            }
            let known = match known.is_empty() {
                true => "it has none".to_owned(),
                false => format!("it has {}", known.join(", ")),
            };
            return Err(PyTypeError::new_err(format!(
                "`{}` has no input `{input}` to connect: {known}",
                target.get().name
            )));
        }
    }
    let mut derived: Vec<(Py<Node>, Py<Node>)> = Vec::new();
    for node in &all {
        let is_target = node.is(target);
        let declared = &node.get().declared;
        let map = |other: &Py<Node>| {
            let found = derived.iter().find(|(from, _)| from.is(other));
            found.map_or(other, |(_, to)| to).clone_ref(py)
        };
        let mut bound = replaced(py, &declared.bound, &map)?;
        let mut changed = references(py, &declared.bound)?
            .iter()
            .any(|r| derived.iter().any(|(from, to)| from.is(r) && !from.is(to)));
        for connection in connections {
            let input = &connection.input;
            if !(is_target && declared.inputs.contains(input) || open(declared, input)) {
                continue;
            }
            changed = true;
            bound.bindings.retain(|(n, _)| n != input);
            bound.transforms.retain(|(n, _)| n != input);
            bound
                .bindings
                .push((input.clone(), connection.source.clone_ref(py)));
            if let Some(applied) = &connection.applied {
                bound.transforms.push((input.clone(), applied.clone_ref(py)));
            }
        }
        if !changed && !is_target {
            continue;
        }
        let new = Declaration {
            origin: declared.origin,
            bound,
            settings: declared.settings.clone(),
            module: match (&module, is_target) {
                (Some(module), true) => module.clone(),
                _ => declared.module.clone(),
            },
            name: match is_target {
                true => name.clone(),
                false => declared.name.clone(),
            },
            inputs: declared.inputs.clone(),
            defines: declared.defines.as_ref().map(|(ty, choice, optional)| {
                let choice = choice.as_ref().map(|c| c.clone_ref(py));
                (ty.clone(), choice, *optional)
            }),
            decider: declared.decider.as_ref().map(|(ty, choice)| {
                (ty.clone(), choice.as_ref().map(|c| c.clone_ref(py)))
            }),
            made: Vec::new(),
        };
        let shown = new
            .name
            .clone()
            .unwrap_or_else(|| node.get().name.clone());
        let new = Py::new(py, Node::declaration(py, new, shown))?;
        derived.push((node.clone_ref(py), new));
    }
    let made = derived.into_iter().find(|(from, _)| from.is(target));
    Ok(made.map_or_else(|| target.clone_ref(py), |(_, to)| to))
}

/// What `source` gives, to tell whether two uses take the same.
fn describe(py: Python<'_>, source: &Source) -> PyResult<String> {
    let node = |n: &Py<Node>| format!("n{}", n.get().id.0);
    let parameter = |p: &Py<Parameter>| format!("p{:p}", p.as_ptr());
    let target = |t: &Target| match t {
        Target::Node(n) => node(n),
        Target::Parameter(p) => parameter(p),
    };
    let repr = |v: &Py<PyAny>| v.bind(py).repr().map(|r| r.to_string());
    Ok(match source {
        Source::Progress => "progress".into(),
        Source::Cancel => "cancel".into(),
        Source::Run => "run".into(),
        Source::Parameters => "parameters".into(),
        Source::Unconnected => "unconnected".into(),
        Source::Setter(t) => format!("set {}", target(t)),
        Source::Node(n) => node(n),
        Source::Query { node: n, .. } => format!("history {}", node(n)),
        Source::Table { class, all } => format!("table {:p} {all}", class.as_ptr()),
        Source::Parameter(p) => parameter(p),
        Source::Override(o) => {
            let o = o.get();
            let mut values = Vec::new();
            for (name, value) in &o.values {
                values.push(format!("{name:?}={}", repr(value)?));
            }
            values.sort();
            format!("override {} {}", node(&o.node), values.join(","))
        }
        Source::Conditional(c) => {
            let c = c.get();
            let mut text = match &c.condition {
                Some(Condition::Target(t)) => target(t),
                Some(Condition::Result(n)) => node(n),
                None => "chooses".into(),
            };
            for ((label, branch), value) in c.branches.iter().zip(&c.values) {
                let of = match branch {
                    BranchOf::Node(n) => node(n),
                    BranchOf::Parameter(t) => target(t),
                    BranchOf::Constant => repr(value)?,
                };
                text.push_str(&format!(" {label:?}:{of}"));
            }
            text
        }
    })
}

/// What a node made of `bound` takes.
fn key(
    py: Python<'_>,
    bound: &BoundFunction,
    map: &dyn Fn(&Py<Node>) -> Py<Node>,
) -> PyResult<Vec<String>> {
    let mut found = Vec::new();
    for (input, source) in &bound.bindings {
        found.push(format!("{input}={}", describe(py, source)?));
    }
    for (input, applied) in &bound.transforms {
        found.push(format!("{input} via {:p}", applied.function.as_ptr()));
    }
    for node in references(py, bound)? {
        found.push(format!("of n{}", map(&node).get().id.0));
    }
    found.sort();
    Ok(found)
}

/// Whether a node of the graph is called `name`.
fn taken(name: &str) -> bool {
    global().graph.nodes.iter().any(|n| n.name == name)
}

/// The override names of the file of a library, such as `scale.factor`, as the
/// nodes made for this use are called.
fn rename_overrides(
    py: Python<'_>,
    bound: &mut BoundFunction,
    made: &[(Py<Node>, Py<Node>)],
) -> PyResult<()> {
    for (_, source) in &mut bound.bindings {
        let Source::Override(o) = source else {
            continue;
        };
        let o = o.get();
        let values = o.values.iter().map(|(name, value)| {
            let renamed = name.rsplit_once('.').and_then(|(of, input)| {
                let found = made.iter().find(|(declared, _)| {
                    let node = declared.get();
                    node.name == of || function_name(py, &node.func) == of
                });
                found.map(|(_, node)| format!("{}.{input}", node.get().name))
            });
            (renamed.unwrap_or_else(|| name.clone()), value.clone_ref(py))
        });
        let new = Override {
            node: o.node.clone_ref(py),
            values: values.collect(),
        };
        *source = Source::Override(Py::new(py, new)?);
    }
    Ok(())
}

/// Makes the node of `target` in the graph, and of the declarations it takes
/// from, as far as they are not there.
fn instantiate(py: Python<'_>, target: &Py<Node>, name: Option<String>) -> PyResult<Py<Node>> {
    let all = closure(py, target)?;
    let declared = &target.get().declared;
    let library = declared.of_a_library();
    let own = name.clone().or_else(|| declared.name.clone());
    let fallback = |node: &Node| match node.declared.of_a_library() {
        true => format!(
            "{}.{}",
            module_of(py, &node.func),
            function_name(py, &node.func)
        ),
        false => function_name(py, &node.func),
    };
    let target_name = own.clone().unwrap_or_else(|| fallback(target.get()));
    // Before anything is added.
    let refused = |name: &str| {
        PyValueError::new_err(format!(
            "a node called `{name}` is in the graph already: pass name= to use it again"
        ))
    };
    let shared = |node: &Py<Node>| {
        let g = global();
        let origin = node.get().declared.origin;
        g.instances
            .iter()
            .any(|i| i.origin == origin && !i.used)
    };
    if taken(&target_name) && !(library && shared(target)) {
        return Err(refused(&target_name));
    }
    let mut made: Vec<(Py<Node>, Py<Node>)> = Vec::new();
    for node in &all {
        let is_target = node.is(target);
        let declared = &node.get().declared;
        let map = |other: &Py<Node>| {
            let found = made.iter().find(|(from, _)| from.is(other));
            found.map_or(other, |(_, to)| to).clone_ref(py)
        };
        let mut bound = replaced(py, &declared.bound, &map)?;
        rename_overrides(py, &mut bound, &made)?;
        let key = key(py, &bound, &map)?;
        let found = declared.of_a_library().then(|| {
            let g = global();
            let mut same = g.instances.iter().enumerate().filter(|(_, i)| {
                i.origin == declared.origin && i.key == key
            });
            // What a use names is another node, unless this one only came with
            // another and goes by that name.
            same.find(|(_, i)| {
                !is_target || (!i.used && own.as_ref().is_none_or(|n| *n == i.node.get().name))
            })
            .map(|(at, i)| (at, i.node.clone_ref(py)))
        });
        if let Some((at, instance)) = found.flatten() {
            if is_target {
                global().instances[at].used = true;
            }
            made.push((node.clone_ref(py), instance));
            continue;
        }
        let called = if is_target {
            if taken(&target_name) {
                return Err(refused(&target_name));
            }
            target_name.clone()
        } else {
            let base = declared.name.clone().unwrap_or_else(|| fallback(node.get()));
            if !taken(&base) {
                base
            } else {
                let Some(use_name) = &own else {
                    return Err(PyValueError::new_err(format!(
                        "`{target_name}` needs a `{base}` of its own, as it connects it \
                         otherwise than the one in the graph: pass name="
                    )));
                };
                format!("{use_name}.{}", function_name(py, &node.get().func))
            }
        };
        // A node of the graph keeps what it was made with, to be used again.
        let effective = Declaration {
            origin: declared.origin,
            bound,
            settings: declared.settings.clone(),
            module: declared.module.clone(),
            name: None,
            inputs: declared.inputs.clone(),
            defines: None,
            decider: None,
            made: made
                .iter()
                .map(|(from, to)| (from.clone_ref(py), to.clone_ref(py)))
                .collect(),
        };
        let instance = Py::new(py, register(py, Arc::new(effective), called)?)?;
        if declared.of_a_library() {
            global().instances.push(Instance {
                origin: declared.origin,
                key,
                node: instance.clone_ref(py),
                used: is_target,
            });
        }
        made.push((node.clone_ref(py), instance));
    }
    let found = made.into_iter().find(|(from, _)| from.is(target));
    Ok(found.expect("the target is made last").1)
}

fn check_name(name: &str) -> PyResult<()> {
    let bad = |c: char| c.is_control() || matches!(c, '=' | '/' | '\\');
    if name.is_empty() || name.trim() != name || name.contains(bad) {
        return Err(PyValueError::new_err(format!(
            "a node cannot be called {name:?}: a name is not empty, has no spaces around it \
             and no `=`, `/` or `\\`"
        )));
    }
    Ok(())
}

/// `node.with_inputs(name=..., **inputs)`.
pub(crate) fn with_inputs(
    node: &Bound<'_, Node>,
    name: Option<String>,
    inputs: Option<&Bound<'_, PyDict>>,
) -> PyResult<Py<Node>> {
    let py = node.py();
    let target = node.as_unbound().clone_ref(py);
    if let Some(name) = &name {
        check_name(name)?;
    }
    if !node.get().library && node.get().epoch != global().epoch {
        return Err(PyValueError::new_err(format!(
            "`{}` is from before `clear_graph()` was called",
            node.get().name
        )));
    }
    let mut connections = Vec::new();
    for (input, value) in inputs.into_iter().flat_map(|d| d.iter()) {
        let input: String = input.extract()?;
        let (source, applied) = bound_source(py, &input, &value)?;
        connections.push(Connection {
            input,
            source,
            applied,
        });
    }
    let frame = caller(py)?;
    let globals = frame.getattr("f_globals")?;
    let declaring = globals.call_method1("get", (MARK,))?.is_truthy()? && at_module_level(&frame)?;
    if declaring {
        // A library using a node: its own nodes may be bound to what it gets.
        let module: String = globals.get_item("__name__")?.extract()?;
        if !node.get().library {
            return Err(PyValueError::new_err(format!(
                "`{}` is in the graph already, and a library uses only nodes of libraries",
                node.get().name
            )));
        }
        return connect(py, &target, &connections, name, Some(module));
    }
    let connected = connect(py, &target, &connections, name.clone(), None)?;
    instantiate(py, &connected, name)
}
