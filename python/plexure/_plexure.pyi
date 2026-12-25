from collections.abc import Callable, Mapping, Sequence
from os import PathLike
from typing import Any, Generic, Literal, ParamSpec, TypeVar, overload

P = ParamSpec("P")  # noqa: PYI001
R = TypeVar("R")  # noqa: PYI001
T = TypeVar("T")  # noqa: PYI001

def version() -> str:
    """Return the Plexure version."""

def add(a: int, b: int) -> int:
    """Add two integers (placeholder)."""

class Parameter(Generic[T]):
    """An explicit parameter; one value is shared by every input bound to it.

    It is made with its type: ``Parameter[int]("count")``.

    ``min`` and ``max`` (inclusive) limit ``float`` and ``int`` values, and
    ``step`` gives them arrows adding and subtracting it. ``min_length`` and
    ``max_length`` limit the characters of a ``str``. ``choices`` (of ``float``,
    ``int``, ``bool``, ``str`` and ``pathlib.Path``, and not with the former) is a
    list of values,
    or a dict from what is shown to the value. ``default`` (with a dict also one of its keys) is the value until one
    is entered. ``description`` says what it is for, in Markdown: the UI shows it
    when the pointer is over its name.

    A ``pathlib.Path`` has a file picker. ``extensions``, such as
    ``[".csv", ".parquet"]``, filters the files, and ``path_type`` says whether a
    ``"file"``, a ``"directory"`` or ``"both"`` can be picked (by default
    ``"file"`` with extensions, else ``"both"``).

    ``keep_recent`` (``str`` and ``pathlib.Path``, not with ``choices``) keeps the
    values used in the database, to pick them again: ``True`` for the last 20, or
    how many. ``enable_search`` adds a fuzzy search to the choices or recent
    values, where those are strings.

    A node can also return one, annotated ``Parameter[T]``, to say what its
    parameter is like: ``@bind`` inputs to that node to give them the value. It
    then has the name of the node. Annotated ``Parameter[T] | None``, the node
    may return ``None``: the parameter is not used then, and the inputs bound to
    it get ``None`` or their default.
    """

    name: str | None
    @property
    def type(self) -> str: ...
    def __init__(
        self,
        name: str | None = None,
        *,
        min: float | None = None,
        max: float | None = None,
        step: float | None = None,
        min_length: int | None = None,
        max_length: int | None = None,
        choices: list[T] | tuple[T, ...] | dict[str, T] | None = None,
        default: T | str | None = None,
        description: str | None = None,
        extensions: str | list[str] | tuple[str, ...] | None = None,
        path_type: Literal["file", "directory", "both"] | None = None,
        keep_recent: bool | int | None = None,
        enable_search: bool = False,
    ) -> None: ...

class Node(Generic[P, R]):
    """A node of the compute graph. Calling it calls the decorated function."""

    name: str
    @property
    def func(self) -> Callable[P, R]: ...
    def __call__(self, *args: P.args, **kwargs: P.kwargs) -> R: ...
    def with_inputs(self, *, name: str | None = None, **inputs: object) -> Node[P, R]:
        """A new node computing the same function, with ``inputs`` bound to what
        they are given, as by :func:`bind`. It is how a node of a library (see
        :func:`library`) is used, and how a node is used again.

        ``name`` is that of the node: else it is the function's (of a library,
        with the module before it, as ``signal.spectrum``), and a second use
        has to pass it. An input of this name is connected here, and every
        input to be connected (:class:`Input`) of that name upstream in the
        library. What a use takes from the library comes with it, shared with
        other uses unless it takes something else there.
        """

class Input:
    """To bind an input to which is to be connected by ``with_inputs``, and is no
    parameter. A node with an input which is not connected is disabled, and so
    is what takes its result.
    """

def library() -> None:
    """Says that the file calling it is a library of nodes: its ``@node()``
    functions are only in the graph where ``with_inputs`` uses them, and the file
    is not opened by itself. Call it before the first node of the file.
    """

class _BoundFunction(Generic[P, R]):
    def __call__(self, *args: P.args, **kwargs: P.kwargs) -> R: ...

class _Bind:
    def __call__(self, target: Callable[P, R]) -> _BoundFunction[P, R]: ...

class _NodeDecorator:
    def __call__(self, target: Callable[P, R]) -> Node[P, R]: ...

def node(
    *,
    browser: bool = False,
    cache: bool = False,
    cache_size: int | None = None,
    persist: bool | Literal["file", "inline", "compress"] = False,
    version: str | None = None,
    confirm: bool = False,
    lazy: bool = False,
    worker: str | None = None,
    disable: bool = False,
    pure: bool = True,
    tracked_by: Literal["inputs", "value"] = "inputs",
) -> _NodeDecorator:
    """Turn a function into a node of the global compute graph.

    With ``browser=True`` the web UI computes it in the browser. Only other browser
    nodes can be bound to it. It has no effect on the native UI.

    With ``cache=True`` its results are kept in memory by the values of the
    parameters upstream, and used instead of calling it again; ``cache_size`` keeps
    only that many, the least recently used one making room.

    With ``persist`` they are kept in a database, across restarts: results which are
    ``float``, ``int``, ``bool``, ``str``, Polars data frames, numpy arrays, PIL
    images or dicts, lists, tuples and pydantic models. ``version`` is then needed:
    change it whenever the node would return something else for the same
    parameters.

    ``persist=True`` keeps primitive results in the database and the others in files of
    the data storage. ``"file"`` says the latter, ``"inline"`` keeps arrays and
    structured data in the database and ``"compress"`` compresses the files of
    arrays, images and the arrays and images in structured data.

    With ``worker="name"`` it is computed in a worker process of its own, which the
    nodes of the same name share: a crash in it leaves the rest running. The results
    of other workers are copied to it, and its own from it, which objects such as a
    ``Gst.Pipeline`` cannot be; nodes passing those around need the same name.

    With ``confirm=True`` the user has to confirm every call of the function;
    until then it, and what depends on it, does not run. Stored results are used
    without asking.

    With ``lazy=True`` it is only computed once its result is in view in a tab, or
    a node which is computed needs it.

    With ``disable=True`` it is not computed, and neither is what takes its
    result; this cannot be undone in the UI or on the command line, where a node
    without it can be disabled and enabled.

    A node is taken to return the same for the same inputs. With ``pure=False``
    (it asks a server, reads the clock, draws random numbers without a seed)
    nothing of it, or of what takes from it, is kept over a reload.

    ``tracked_by`` says when kept results of the nodes downstream still hold: by
    default (``"inputs"``) as long as what this node is computed from is the same;
    with ``"value"`` as long as it returns the same, whatever it was computed from.
    That is for a node which often comes to the same result, such as one which loads
    a file or asks a server (also with ``pure=False``). It has to return what
    ``persist`` can store, or an enum or ``Literal``. Only nodes with ``cache`` or
    ``persist`` have kept results.
    """

class _Query:
    """What is queried, to bind an input to."""

_M = TypeVar("_M", bound=type)

class _MetadataDecorator:
    def __call__(self, cls: _M) -> _M: ...

def metadata(
    keys: Node[..., Any] | Parameter[Any] | list[Node[..., Any] | Parameter[Any]],
    many: bool = False,
) -> _MetadataDecorator:
    """Declares what the user enters about what nodes show: a dataclass or
    pydantic model with fields of the types ``float``, ``int``, ``bool``, ``str``,
    enums, flags and ``Literal``, and at most one of :class:`plexure.Rectangle`,
    :class:`plexure.Point` and :class:`plexure.Polygon`, which is where on an image
    a record is.

    It is kept in the database by the values of the parameters ``keys``, each a
    ``Parameter`` with a name or a node returning one (which must be defined first). With ``many=True`` there can be more than one record
    for the same values of them, else one.

    Enter it with ``@image(annotate=...)`` and read it with :func:`query`.
    """

@overload
def query(node: Node[..., Any], what: Literal["history"] | None = None) -> _Query:
    """What the database has: of a ``persist`` node, all its results, or of a class
    decorated with :func:`metadata`, what the user entered. Bind it:
    ``@bind(experiments=query(experiment))``.

    For a node: all results of a ``persist`` node returning ``float``, ``int``,
    ``bool`` or ``str``, as a Polars data frame. It has the rows of the node's current
    version: a column per parameter upstream of it, the versions of the versioned
    nodes upstream and ``result``. The parameters of ``node`` are not parameters of
    the node querying it.

    The node querying does not wait for ``node``, and is computed again whenever
    what it is given changes.
    """

@overload
def query(table: type, *, all: bool = False) -> _Query:
    """What the user entered in a table (a class decorated with :func:`metadata`),
    **saved**: what is not saved yet is not given. For the current values of the
    parameters it is kept by (which become parameters of the node querying it),
    as ``list[Model]`` (for a batch ``list[list[Model]]``), ``Model | None`` for a
    table with one record per key, or a Polars data frame by the annotation of
    the input, where a shape is one struct column. With ``all=True``, data frames
    only, the records of all values.

    The node querying does not wait for the node which edits the table, may be
    that node, and is computed again whenever what it is given changes.
    """

class Setter:
    """A function setting a parameter, to bind an input to."""

def setter(target: Node[..., Any] | Parameter[Any]) -> Setter:
    """A function which sets ``target``, an explicit parameter or a node returning
    one, for the callbacks of a plot: ``@bind(choose=setter(sample))``.

    The input gets a ``plexure.SetValue[T]``; ``None`` unsets. It only works
    while a user's event is handled, such as a pick or a click, and sets a value
    as if it were typed. ``target`` must not be upstream of the node.
    """

class Conditional:
    """One of several sources, chosen by a parameter, to bind an input to."""

@overload
def conditional(
    source: Node[..., Any] | Parameter[Any],
    condition: Node[..., Parameter[bool]] | Node[..., bool] | Parameter[bool],
) -> Conditional: ...
@overload
def conditional(
    source: Mapping[Any, Any],
    condition: Node[..., Any] | Parameter[Any],
) -> Conditional: ...
@overload
def conditional(source: Sequence[Any] | Mapping[str, Any]) -> Conditional: ...
def conditional(source: Any, condition: Any = None) -> Conditional:
    """An input which is fed by one of several sources, chosen by the value of a
    parameter. Only the chosen source is computed, and the parameters only the
    others have do not count. Bind it: ``@bind(x=conditional(...))``.

    - ``conditional(source, flag)``: ``source`` (a node or a Parameter) where the
      ``bool`` parameter ``flag`` (or the result of a node returning a ``bool``)
      is true, else ``None`` (or the default of the input), so the input is
      annotated ``T | None`` or has a default.
    - ``conditional({key: source, ...}, which)``: the source of the key which
      the value of the parameter ``which`` (or the result of a node returning
      ``str``, ``int``, ``bool``, an enum or a ``Literal``) is. Keys are of
      that type: ``str``, ``int``, ``bool``, enum members or ``Literal`` values.
      A source is a node, a Parameter or a constant. Where a value has no key
      the input does without, as above, unless the keys cover all of them.
    - ``conditional([a, b])``: the same, for a parameter of the input itself
      which the user chooses from, by the names of the nodes and parameters (or
      the values of constants). ``conditional({"name": a, "other": b})`` does so
      with the keys as the names.

    The condition is a Parameter, a node returning one, or a node returning a plain
    value (which that node is computed for first), as a ``condition=`` argument or
    the second one.
    """

class Override:
    """A node computed with some parameters set otherwise, to bind an input to
    (made by :func:`override`)."""

    def __init__(self, node: Node[..., Any], values: Mapping[str, object]) -> None: ...

def override(node: Node[..., Any], /, **values: object) -> Override:
    """``node`` computed as if the parameters named here had these values,
    whatever the user set, to bind an input to:
    ``@bind(exact=override(solve, method="exact"), fast=solve)``.

    A name is that of an explicit parameter, or ``node.input`` for an implicit
    one; it has to be one ``node`` depends on, and the value one it may have
    (of an enum or ``Literal`` the member, value or name). The overridden
    parameters do not affect the node taking the input through it. The result
    is shared with every other place computing ``node`` for the same values:
    results kept with ``cache`` or ``persist`` are found by both.
    """

class Transform:
    """What a source gives, passed through a function, to bind an input to
    (made by :func:`plexure.transform`)."""

    def __init__(
        self,
        source: Node[..., Any] | Parameter[Any] | _Query | Conditional | Override,
        function: Callable[[Any], object],
        text: str,
    ) -> None: ...
    @property
    def text(self) -> str:
        """What the graph says of the function."""

def bind(
    **bindings: Node[..., Any]
    | Parameter[Any]
    | _Query
    | Setter
    | Conditional
    | Override
    | Transform
    | Input,
) -> _Bind:
    """Bind inputs of a function to other nodes, explicit parameters, queries,
    setters, one of several sources by :func:`conditional`, a node computed
    with some parameters set otherwise by :func:`override`, or what one of
    these gives passed through a function, by :func:`plexure.transform`.

    Bound to a node returning a ``Parameter``, an input gets the value of that
    parameter.

    Apply below ``@node()``.
    """

class _SelectDecorator:
    def __call__(self, target: Callable[P, R]) -> _BoundFunction[P, R]: ...

def select(**columns: Node[..., Any] | Parameter[Any]) -> _SelectDecorator:
    """Have the user set parameters by selecting a row of the data frames a node
    returns: ``@select(id=sample)`` sets ``sample`` to the row's ``id``.

    A target is an explicit parameter or a node returning a ``Parameter``, and not
    one upstream of the node. On a ``persist`` node returning ``float``, ``int``,
    ``bool`` or ``str`` it applies to the table of stored results, whose rows also
    restore the parameters upstream. Apply below ``@node()``.
    """

class _ImageDecorator:
    def __call__(self, target: Callable[P, R]) -> _BoundFunction[P, R]: ...

def image(
    dims: str | None = None,
    vmin: float | None = None,
    vmax: float | None = None,
    *,
    overlay: Node[..., Any] | list[Node[..., Any]] | None = None,
    annotate: type | list[type] | None = None,
) -> _ImageDecorator:
    """Show the arrays a node returns as images.

    ``dims`` names the axes, separated by ``x``: ``H`` and ``W``, optionally ``B``
    (batch) and the number of channels (1, 3 or 4), e.g. ``"BxHxWx3"``. ``vmin``
    and ``vmax`` default to the limits of integer data types and to 0 and 1
    otherwise. Apply below ``@node()``.

    ``overlay`` draws what a node returns (shapes such as
    :class:`plexure.Rectangle`, or a list of them) on the images: it does not wait
    for that node, nor get its result. ``dims`` is only needed for arrays.

    With ``annotate``, a class decorated with :func:`metadata` or a list of them,
    the user can enter what it says on the images: draw its shape, fill in its fields.
    Changes are kept apart until the user saves them; read what is saved with
    :func:`query`. The parameters it is kept by have to be upstream of the node.
    """

def _is_color(text: str) -> bool: ...
def claimed_plugin(annotation: str) -> str | None:
    """The plugin which claims results annotated like this, by its name."""

class _ViewDecorator:
    def __call__(self, target: Callable[P, R]) -> _BoundFunction[P, R]: ...

def view(plugin: str) -> _ViewDecorator:
    """Show what a node returns with a plugin (``"gstreamer"``), even if its
    annotation does not say so. Apply below ``@node()``. Plugins have decorators
    of their own, such as ``plexure.ext.gstreamer.pipeline``.
    """

class _PlotDecorator:
    def __call__(self, target: Callable[P, R]) -> _BoundFunction[P, R]: ...

def plot(
    *,
    backend: Literal["agg", "svg"] | None = None,
    resolution: Literal["figure", "area"] | tuple[int, int] | None = None,
    interactive: bool | None = None,
) -> _PlotDecorator:
    """Set how the plots a node returns are shown, unless the tab of a plot says
    otherwise.

    Plots are interactive by default: the mouse and keyboard go to matplotlib, for
    panning, zooming, rotating, the figure's own callbacks, widgets and animations.
    ``interactive=False`` shows a picture instead, as do ``backend`` and
    ``resolution``, which say how it is drawn: ``backend`` is ``"agg"`` (pixels) or
    ``"svg"``; for agg, ``resolution`` is ``"figure"`` (the figure's size at twice
    its dpi), ``"area"`` (the size of the tab) or ``(width, height)`` in pixels.
    Apply below ``@node()``.
    """

def graph_json() -> str:
    """The global compute graph as a JSON document."""

def clear_graph() -> None:
    """Remove everything from the global compute graph."""

def node_functions() -> list[Callable[..., Any]]:
    """The node functions of the global graph, in node order (used by the worker)."""

def node_annotations() -> list[dict[str, tuple]]: ...
def table_classes() -> list[tuple | None]: ...
def node_decisions() -> list[tuple[str, list[tuple[str, Any]] | None] | None]:
    """For every node whose result decides a conditional binding: its type and, for
    an enum or Literal, ``(label, value)`` pairs (used by the worker)."""

def node_choices() -> list[dict[str, list[Any]]]:
    """For every node, the values of its inputs with choices (used by the worker)."""

def node_transforms() -> list[dict[str, Callable[[Any], Any]]]:
    """For every node, the functions applied to what its inputs are given, by
    input name (used by the worker)."""

class Range:
    """The numbers from ``start`` on, ``step`` apart, up to ``stop`` (included if
    it is hit): the values of an axis of a :func:`job`."""

    def __init__(self, start: float, stop: float, step: float) -> None: ...

class AxisValues:
    """What :data:`ALL` and :data:`RECENT` are."""

ALL: AxisValues
"""Every choice of a parameter (of a ``bool``, an enum, a ``Literal`` or one with
``choices``): the values of an axis of a :func:`job`."""

RECENT: AxisValues
"""The values a parameter with ``keep_recent`` has been given before."""

class Export:
    """Where a :func:`job` writes the picture or table of a node: the ``path``, and for
    plots the ``width`` and ``height`` in pixels to draw them at (both, or
    neither for the figure's own size)."""

    path: str
    width: int | None
    height: int | None
    def __init__(
        self,
        path: str | PathLike[str],
        *,
        width: int | None = None,
        height: int | None = None,
    ) -> None: ...

def job(
    name: str,
    *,
    targets: Node[..., Any] | Sequence[Node[..., Any]],
    confirmed: Node[..., Any] | Sequence[Node[..., Any]] | None = None,
    axes: Mapping[
        Parameter[Any] | Node[..., Any] | str, Sequence[Any] | Range | AxisValues
    ]
    | None = None,
    exports: Mapping[Node[..., Any], str | PathLike[str] | Export] | None = None,
    base: str | PathLike[str] | None = None,
    automatic: bool = False,
    parallel: int = 1,
) -> None:
    """Declare a job of this file: the ``targets`` (nodes which keep results with
    ``cache`` or ``persist``, or images, plots and tables which are exported) are
    computed for every combination of the values of ``axes`` in the background, and
    the pictures and tables of ``exports`` are written to files. It is listed with the jobs of
    the UI and of ``plexure job``, marked as from the code; it can be started,
    paused and cancelled there but not changed (the file is where it changes).

    ``axes`` maps a ``Parameter``, or the label of a parameter as ``plexure job``
    names it (``"node.input"`` for an implicit one), to its values: a list (as
    the UI would show them, enum members as they are), ``plexure.Range(start,
    stop, step)``, ``plexure.ALL`` or ``plexure.RECENT``; the last axis changes
    fastest. ``exports`` maps a node to the path of its file, relative to
    ``base`` (by default the root), with ``{node}``, ``{index}`` and the labels of
    the axes in braces, or ``""`` for the default; or to :class:`Export`.
    ``confirmed`` lists the nodes with ``confirm=True`` the job may run without
    asking. ``automatic`` jobs run when the file is loaded and again when what
    they compute is recomputed or cleared; the others wait to be started.
    ``parallel`` is how many combinations are computed at a time.

    What is wrong with a job (a target which is not a node, a parameter which
    is not there, a bad path) is shown on the job, not raised: the job cannot be
    started until the file is fixed. A call with wrongly typed arguments raises.
    """

def jobs_json() -> str:
    """The jobs declared with :func:`job`, as JSON (used by the worker)."""
