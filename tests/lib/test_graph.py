import dataclasses
import enum
import importlib.util
import json
import os
import subprocess
import sys
from pathlib import Path
from typing import Literal, Optional

import pytest

import plexure
from plexure import Parameter, bind, image, node, plot, query


@pytest.fixture(autouse=True)
def fresh_graph():
    plexure.clear_graph()
    yield
    plexure.clear_graph()


def by_name(graph, name):
    return next(n for n in graph["nodes"] if n["name"] == name)


def test_example_graph():
    @node()
    def compute() -> int:
        "Some very complex computation"
        return 42

    @node()
    @bind(value=compute)
    def answer(value: int) -> str:
        "Formulate the answer to the ultimate question"
        return f"The answer is {value}"

    g = plexure.graph()
    assert [n["name"] for n in g["nodes"]] == ["compute", "answer"]
    assert g["nodes"][0]["doc"] == "Some very complex computation"
    assert g["nodes"][0]["returns"] == "int"
    (value,) = g["nodes"][1]["inputs"]
    assert value == {
        "name": "value",
        "ty": "int",
        "binding": {"kind": "node", "node": 0},
    }
    # nodes stay callable
    assert compute() == 42
    assert answer(1) == "The answer is 1"


def test_a_refused_node_adds_nothing():
    parameter = Parameter[int]("n")

    @node(browser=True)
    def source() -> int:
        return 1

    def refused(x: int, n: int) -> int:
        return x

    with pytest.raises(ValueError, match="only be bound to browser nodes"):
        node()(bind(x=source, n=parameter)(refused))
    g = plexure.graph()
    assert [n["name"] for n in g["nodes"]] == ["source"]
    assert g["parameters"] == []

    # Which can still be added.
    @node()
    @bind(n=parameter)
    def used(n: int) -> int:
        return n

    assert [p["name"] for p in plexure.graph()["parameters"]] == ["n"]


def test_parameters():
    @node()
    def foo(x: float) -> float:
        return 2 * x

    param = Parameter[float]()

    @node()
    @bind(x=param)
    def bar(x: float) -> float:
        return 2 * x

    @node()
    @bind(y=param, z=bar)
    def baz(y: float, z: float) -> float:
        return 3 * y + z

    g = plexure.graph()
    assert g["parameters"] == [{"id": 0, "ty": "float", "name": None}]
    assert by_name(g, "foo")["inputs"][0]["binding"] == {"kind": "implicit"}
    assert by_name(g, "bar")["inputs"][0]["binding"] == {
        "kind": "parameter",
        "parameter": 0,
    }
    assert [i["binding"]["kind"] for i in by_name(g, "baz")["inputs"]] == [
        "parameter",
        "node",
    ]


def test_stacked_binds_combine():
    @node()
    def a() -> int:
        return 1

    p = Parameter[int]("p")

    @node()
    @bind(x=a)
    @bind(y=p)
    def b(x: int, y: int) -> int:
        return x + y

    kinds = [i["binding"]["kind"] for i in by_name(plexure.graph(), "b")["inputs"]]
    assert kinds == ["node", "parameter"]
    assert plexure.graph()["parameters"][0]["name"] == "p"


def test_annotation_text():
    @node()
    def f(a: list[int], b: "str | None") -> dict[str, float]:
        return {}

    n = by_name(plexure.graph(), "f")
    assert [i["ty"] for i in n["inputs"]] == ["list[int]", "str | None"]
    assert n["returns"] == "dict[str, float]"


def test_none_return_is_an_annotation():
    @node()
    def f() -> None:
        pass

    assert by_name(plexure.graph(), "f")["returns"] == "None"


def test_missing_annotations_are_rejected():
    with pytest.raises(TypeError, match="`x` needs a type annotation"):

        @node()
        def f(x) -> int:
            return 1

    with pytest.raises(TypeError, match="return type annotation"):

        @node()
        def g(x: int):
            return 1

    assert plexure.graph()["nodes"] == []


def test_variadics_are_rejected():
    with pytest.raises(TypeError, match="variadic"):

        @node()
        def f(*args: int) -> int:
            return 1


def test_bind_must_come_after_node():
    @node()
    def a() -> int:
        return 1

    with pytest.raises(TypeError, match="below `@node"):

        @bind(x=a)
        @node()
        def b(x: int) -> int:
            return x


def test_bind_errors():
    @node()
    def a() -> int:
        return 1

    with pytest.raises(TypeError, match="no parameter `nope`"):

        @node()
        @bind(nope=a)
        def b(x: int) -> int:
            return x

    with pytest.raises(
        TypeError, match="only be bound to a node, a Parameter, a query"
    ):
        bind(x=3)

    with pytest.raises(TypeError):
        bind()

    with pytest.raises(ValueError, match="more than once"):

        @node()
        @bind(x=a)
        @bind(x=Parameter[int]())
        def c(x: int) -> int:
            return x


def test_cannot_decorate_twice():
    @node()
    def a() -> int:
        return 1

    with pytest.raises(TypeError, match="already a node"):
        node()(a)


def test_stale_objects_are_rejected_after_clear():
    @node()
    def a() -> int:
        return 1

    plexure.clear_graph()
    with pytest.raises(ValueError, match="clear_graph"):

        @node()
        @bind(x=a)
        def b(x: int) -> int:
            return x


def test_json_matches_graph():
    @node()
    def a() -> int:
        return 1

    assert json.loads(plexure.graph_json()) == plexure.graph()


def test_python_defaults_are_recorded():
    @node()
    def f(
        a: float = 2,
        b: int = -3,
        c: bool = True,
        d: str = "",
        e: int = None,  # noqa: RUF013
        f: list[int] = [],  # noqa: B006
        g: int = 1.5,
        h: int = 0,
        *,
        i: float = 0.5,
        j: int,
    ) -> int:
        return 0

    inputs = by_name(plexure.graph(), "f")["inputs"]
    assert [i.get("default") for i in inputs] == [
        {"text": "2"},
        {"text": "-3"},
        {"text": "true"},
        {"text": ""},
        {"text": None},
        {"text": None},
        {"text": None},
        {"text": "0"},
        {"text": "0.5"},
        None,
    ]


def test_image_is_recorded_on_the_node():

    @node()
    @image(dims="BxHxWx3", vmin=0, vmax=255)
    def batch() -> list:
        return []

    @node()
    @image("HxW")
    @bind(x=batch)
    def above_bind(x: list) -> list:
        return x

    nodes = plexure.graph()["nodes"]
    assert nodes[0]["image"] == {
        "dims": "BxHxWx3",
        "batch": 0,
        "height": 1,
        "width": 2,
        "channel": 3,
        "channels": 3,
        "vmin": 0.0,
        "vmax": 255.0,
    }
    assert (nodes[1]["image"]["vmin"], nodes[1]["image"]["channel"]) == (None, None)
    assert nodes[1]["inputs"][0]["binding"] == {"kind": "node", "node": 0}


def test_image_rejects_mistakes():

    def f() -> list:
        return []

    with pytest.raises(TypeError):
        image()  # dims is required
    with pytest.raises(ValueError, match="unknown dimension `C`"):
        image(dims="HxWxC")
    with pytest.raises(ValueError, match="less than"):
        image(dims="HxW", vmin=1, vmax=0)
    with pytest.raises(TypeError, match="below `@node"):
        image(dims="HxW")(node()(f))
    with pytest.raises(ValueError, match="more than once"):
        image(dims="HxW")(image(dims="HxW")(f))


def test_plot_defaults_are_recorded_on_the_node():

    @node()
    @plot(backend="svg")
    def vector() -> list:
        return []

    @node()
    @plot(resolution=(800, 600))
    @bind(x=vector)
    def fixed(x: list) -> list:
        return x

    @node()
    @bind(x=vector)
    @plot(resolution="area")
    def area(x: list) -> list:
        return x

    @node()
    def undecorated() -> list:
        return []

    @node()
    @plot(interactive=False)
    def picture() -> list:
        return []

    nodes = plexure.graph()["nodes"]
    assert nodes[4]["plot"]["interactive"] is False
    assert nodes[0]["plot"]["backend"] == "svg"
    assert nodes[1]["plot"] == {
        "backend": "agg",
        "resolution": "fixed",
        "width": 800,
        "height": 600,
        "interactive": False,
    }
    # What describes a picture makes one.
    assert [n["plot"]["interactive"] for n in nodes[:3]] == [False] * 3
    assert nodes[2]["plot"]["resolution"] == "plot_area"
    assert "plot" not in nodes[3]


def test_plot_rejects_mistakes():

    def f() -> list:
        return []

    with pytest.raises(ValueError, match="unknown plot backend"):
        plot(backend="pdf")
    with pytest.raises(ValueError, match="SVG has no resolution"):
        plot(backend="svg", resolution="area")
    with pytest.raises(ValueError, match="interactive plot"):
        plot(interactive=True, backend="svg")
    with pytest.raises(ValueError, match="interactive plot"):
        plot(interactive=True, resolution="area")
    with pytest.raises(ValueError, match="`figure`, `area`"):
        plot(resolution="huge")
    with pytest.raises(ValueError, match="50 to 8192"):
        plot(resolution=(10, 600))
    with pytest.raises(TypeError, match="width, height"):
        plot(resolution=(800.5, 600))
    with pytest.raises(TypeError):
        plot("svg")  # keyword arguments only
    with pytest.raises(TypeError, match="below `@node"):
        plot()(node()(f))
    with pytest.raises(ValueError, match="more than once"):
        plot()(plot()(f))


def test_structured_return_annotations_are_marked_displayable():
    import typing
    from collections import namedtuple

    class Config(typing.TypedDict):
        name: str

    Point = namedtuple("Point", "x y")

    annotations = {
        dict: ("dict", True),
        list[int]: ("list[int]", True),
        dict[str, list[int]]: ("dict[str, list[int]]", True),
        tuple[int, ...]: ("tuple[int, ...]", True),
        typing.List[str]: ("typing.List[str]", True),  # noqa: UP006
        Point: ("Point", True),
        Config: (Config.__qualname__, True),
        str: ("str", False),
        bytes: ("bytes", False),
        object: ("object", False),
        dict | None: ("dict | None", False),
    }
    for i, annotation in enumerate(annotations):

        def f() -> None:
            pass

        f.__name__ = f"f{i}"
        f.__annotations__["return"] = annotation
        node()(f)

    nodes = plexure.graph()["nodes"]
    found = [(n["returns"], n.get("displayable", False)) for n in nodes]
    assert found == list(annotations.values())


class Colour(enum.Enum):
    RED = 1
    GREEN = 2
    CRIMSON = 1  # noqa: PIE796, an alias of RED


class Mode(enum.Flag):
    READ = enum.auto()
    WRITE = enum.auto()
    BOTH = READ | WRITE


def test_enums_flags_and_literals_have_choices():
    @node()
    def f(
        colour: Colour = Colour.CRIMSON,
        mode: Mode = Mode.BOTH,
        none: Mode = Mode(0),  # noqa: B008
        case: Literal["x", "y"] = "y",
        mixed: Literal["1", 1, True, None, Colour.GREEN] = 1,  # noqa: PYI061
        number: Literal[1, 2] = True,
        plain: int = 1,
    ) -> Colour:
        return colour

    (n,) = plexure.graph()["nodes"]
    assert n["returns"] == "Colour" and n["displayable"]
    inputs = {i["name"]: i for i in n["inputs"]}
    assert inputs["colour"]["choices"] == {
        "options": ["RED", "GREEN"],
        "multiple": False,
    }
    assert inputs["colour"]["default"] == {"text": "RED"}
    assert inputs["mode"]["choices"] == {
        "options": ["READ", "WRITE"],
        "multiple": True,
    }
    assert inputs["mode"]["default"] == {"text": "READ|WRITE"}
    assert inputs["none"]["default"] == {"text": ""}
    assert inputs["case"]["ty"] == "Literal['x', 'y']"
    assert inputs["case"]["choices"]["options"] == ["x", "y"]
    assert inputs["case"]["default"] == {"text": "y"}
    # Told apart where the plain names would be the same.
    assert inputs["mixed"]["choices"]["options"] == [
        "'1'",
        "1",
        "True",
        "None",
        "<Colour.GREEN: 2>",
    ]
    assert inputs["mixed"]["default"] == {"text": "1"}
    # ``True`` is not the choice ``1``.
    assert inputs["number"]["default"] == {"text": None}
    assert "choices" not in inputs["plain"]


def test_explicit_parameters_have_the_choices_of_their_type():
    param = Parameter[Literal["a", "b"]]()

    @node()
    @bind(x=param)
    def f(x: str = "b") -> str:
        return x

    g = plexure.graph()
    assert g["parameters"][0]["choices"]["options"] == ["a", "b"]
    (x,) = g["nodes"][0]["inputs"]
    assert x["choices"]["options"] == ["a", "b"]
    assert x["default"] == {"text": "b"}


def test_matplotlib_figures_are_told_apart_by_name():
    # Without importing matplotlib: what matters is where the class comes from.
    figure = type("Figure", (), {"__module__": "matplotlib.figure"})
    other = type("Figure", (), {"__module__": "plotly.graph_objs"})

    @node()
    def f() -> figure:
        pass

    @node()
    def g() -> other:
        pass

    returns = [n["returns"] for n in plexure.graph()["nodes"]]
    assert returns == ["matplotlib.figure.Figure", "Figure"]


def test_nodes_say_which_results_are_kept():
    @node()
    def plain() -> int:
        return 1

    @node(cache=True)
    def every() -> int:
        return 1

    @node(cache=True, cache_size=3)
    def some() -> int:
        return 1

    nodes = plexure.graph()["nodes"]
    assert "cache" not in nodes[0]
    assert nodes[1]["cache"] is True and "cache_size" not in nodes[1]
    assert nodes[2]["cache_size"] == 3


@pytest.mark.parametrize(
    ("arguments", "error", "message"),
    [
        ({"cache": 1}, TypeError, "cache"),
        ({"cache": True, "cache_size": 1.5}, TypeError, "cache_size must be an int"),
        ({"cache": True, "cache_size": True}, TypeError, "cache_size must be an int"),
        ({"cache": True, "cache_size": 0}, ValueError, "at least 1"),
        ({"cache_size": 2}, ValueError, "needs cache=True"),
    ],
)
def test_wrong_cache_arguments_are_errors(arguments, error, message):
    with pytest.raises(error, match=message):
        node(**arguments)


def test_inputs_can_query_the_database():
    @node(persist=True, version="1")
    def experiment(a: int) -> float:
        return a

    @node()
    @bind(experiments=query(experiment))
    def summary(experiments: object) -> str:
        return ""

    (_, summary_node) = plexure.graph()["nodes"]
    binding = {"kind": "query", "node": 0, "what": "history"}
    assert summary_node["inputs"][0]["binding"] == binding
    assert repr(query(experiment)) == 'query(experiment, "history")'
    assert repr(query(experiment, "history")) == repr(query(experiment))
    # Nothing of what is queried is a parameter.
    assert plexure.graph()["parameters"] == []


def test_wrong_queries_are_errors():
    @node()
    def plain() -> int:
        return 1

    @node(persist=True, version="1")
    def array() -> list:
        return []

    @node(persist=True, version="1")
    def number() -> int:
        return 1

    with pytest.raises(ValueError, match="only nodes with `persist`"):
        query(plain)
    with pytest.raises(ValueError, match="only nodes returning float"):
        query(array)
    with pytest.raises(TypeError, match="takes a node, or a class decorated"):
        query(len)
    with pytest.raises(ValueError, match="only nodes with `persist`"):
        query(plain, "history")
    with pytest.raises(ValueError, match='what to query is "history"'):
        query(number, "runs")
    for what in [(), ("history",)]:
        with pytest.raises(ValueError, match="`all` is only for tables of metadata"):
            query(number, *what, all=True)

    def f(all: object) -> int:
        return 1

    with pytest.raises(ValueError, match="a browser node has no database"):
        node(browser=True)(bind(all=query(number))(f))
    old = query(number)
    plexure.clear_graph()
    with pytest.raises(ValueError, match="clear_graph"):
        node()(bind(all=old)(f))


def size(values: list) -> int:
    return len(values)


def test_transforms_are_recorded_with_their_text():
    @node()
    def rows() -> list:
        return [1, 2]

    @node(persist=True, version="1")
    def experiment(a: int) -> float:
        return a

    flag = Parameter[bool]("flag")
    n = Parameter[int]("n")

    @node()
    @bind(
        count=plexure.transform(rows, lambda xs: len(xs)),
        named=plexure.transform(rows, size),
        doubled=plexure.transform(n, lambda v: v * 2),
        runs=plexure.transform(query(experiment), lambda df: df.height),
        first=plexure.transform(plexure.conditional(rows, flag), lambda xs: xs[0]),
    )
    def report(
        count: int, named: int, doubled: int, runs: int, first: int | None
    ) -> str:
        return ""

    report_node = by_name(plexure.graph(), "report")
    inputs = {i["name"]: i for i in report_node["inputs"]}
    texts = {name: i.get("transform", {}).get("text") for name, i in inputs.items()}
    assert texts == {
        "count": "lambda xs: len(xs)",
        "named": "size",
        "doubled": "lambda v: v * 2",
        "runs": "lambda df: df.height",
        "first": "lambda xs: xs[0]",
    }
    # The binding is that of the source.
    assert inputs["count"]["binding"] == {"kind": "node", "node": 0}
    assert inputs["doubled"]["binding"]["kind"] == "parameter"
    assert inputs["runs"]["binding"]["kind"] == "query"
    assert inputs["first"]["binding"]["kind"] == "conditional"
    # Without one, the input says nothing of it.
    assert "transform" not in by_name(plexure.graph(), "experiment")["inputs"][0]
    # Long ones are shortened; what is not a function says what it is.
    long = plexure.transform(
        rows, lambda xs: [x + 1 for x in xs if x > 0 and x < 1000 and x != 7]
    )
    assert len(long.text) == 60 and long.text.endswith("…")
    assert plexure.transform(rows, len).text == "len"


class Method(enum.Enum):
    EXACT = "exact"
    FAST = "fast"


def test_overrides_are_recorded_by_parameter_with_the_text_of_their_values():
    method = Parameter[Method]("method")
    tolerance = Parameter[float]("tolerance", min=0.0)

    @node()
    @bind(method=method, tolerance=tolerance)
    def solve(method: Method, tolerance: float, steps: int) -> float:
        return 0.0

    @node()
    @bind(
        exact=plexure.override(solve, method=Method.EXACT, **{"solve.steps": 10}),
        named=plexure.override(solve, method="FAST", tolerance=0.5),
        fast=solve,
        rounded=plexure.transform(plexure.override(solve, tolerance=1), round),
    )
    def compare(exact: float, named: float, fast: float, rounded: int) -> float:
        return exact - fast

    graph = plexure.graph()
    inputs = {i["name"]: i for i in by_name(graph, "compare")["inputs"]}

    def explicit(parameter: int) -> dict[str, object]:
        return {"kind": "explicit", "parameter": parameter}

    assert inputs["exact"]["binding"] == {"kind": "node", "node": 0}
    assert inputs["exact"]["overrides"] == [
        {"key": explicit(0), "value": "EXACT"},
        {"key": {"kind": "implicit", "node": 0, "input": 2}, "value": "10"},
    ]
    assert inputs["named"]["overrides"] == [
        {"key": explicit(0), "value": "FAST"},
        {"key": explicit(1), "value": "0.5"},
    ]
    assert "overrides" not in inputs["fast"]
    assert inputs["rounded"]["overrides"] == [{"key": explicit(1), "value": "1"}]
    assert inputs["rounded"]["transform"] == {"text": "round"}
    assert "override(solve, tolerance=1)" == repr(plexure.override(solve, tolerance=1))


def test_wrong_overrides_are_errors():
    tolerance = Parameter[float]("tolerance", min=0.0)

    @node()
    @bind(tolerance=tolerance)
    def solve(tolerance: float) -> float:
        return tolerance

    @node()
    def limit() -> Parameter[int]:
        return Parameter[int](min=0)

    def bound(**values: object) -> None:
        @node()
        @bind(x=plexure.override(solve, **values))
        def taking(x: float) -> float:
            return x

    with pytest.raises(ValueError, match="does not depend on: it depends on tolerance"):
        bound(steps=1)
    with pytest.raises(ValueError, match="cannot set `tolerance` to 'x'"):
        bound(tolerance="x")
    with pytest.raises(ValueError, match="cannot set `tolerance` to `-1`"):
        bound(tolerance=-1)
    with pytest.raises(TypeError, match="at least one"):
        plexure.override(solve)
    with pytest.raises(TypeError, match="takes a node, not"):
        plexure.override(plexure.transform(solve, abs), tolerance=1)  # pyright: ignore[reportArgumentType]
    with pytest.raises(TypeError, match="defines a parameter"):
        plexure.override(limit, x=1)
    assert [n["name"] for n in plexure.graph()["nodes"]] == ["solve", "limit"]


def test_wrong_transforms_are_errors():
    @node()
    def rows() -> list:
        return [1, 2]

    n = Parameter[int]("n")

    @plexure.metadata(keys=n)
    @dataclasses.dataclass
    class Note:
        text: str = ""

    with pytest.raises(TypeError, match="compose them in one function"):
        plexure.transform(plexure.transform(rows, len), len)
    with pytest.raises(TypeError, match="cannot take a setter"):
        plexure.transform(plexure.setter(n), len)
    with pytest.raises(TypeError, match="records of a table of metadata"):
        plexure.transform(query(Note), len)
    with pytest.raises(TypeError, match="cannot take 3"):
        plexure.transform(3, len)  # pyright: ignore[reportArgumentType]
    with pytest.raises(TypeError, match="cannot take .*Run"):
        plexure.transform(plexure.Run, len)  # pyright: ignore[reportArgumentType]
    with pytest.raises(TypeError, match="needs a function"):
        plexure.transform(rows, 3)  # pyright: ignore[reportArgumentType]


def test_nodes_say_what_goes_into_a_database():
    class Colour(enum.Enum):
        RED = 1

    @node(persist=True, version="2")
    def stored(
        a: float = 1.0,
        b: list = (1, "x", None, b"y", Colour.RED),
        c: dict = {},  # noqa: B006
        d: object = (1.5, True),
    ) -> float:
        return a

    @node(version="v")
    def versioned() -> int:
        return 1

    nodes = plexure.graph()["nodes"]
    assert nodes[0]["persist"] is True and nodes[0]["version"] == "2"
    assert "persist" not in nodes[1] and nodes[1]["version"] == "v"
    defaults = [i["default"] for i in nodes[0]["inputs"]]
    # Only of what cannot be given a value, and if it always looks the same.
    assert "repr" not in defaults[0]
    colour = f"{Colour.__qualname__}.RED"
    assert defaults[1]["repr"] == f"(1, 'x', None, b'y', {colour},)"
    assert "repr" not in defaults[2]
    assert defaults[3]["repr"] == "(1.5, True,)"


@pytest.mark.parametrize(
    ("arguments", "error", "message"),
    [
        ({"persist": 1}, TypeError, "persist must be"),
        ({"persist": "yes"}, ValueError, "persist must be"),
        ({"persist": "file"}, ValueError, "needs a version"),
        ({"version": 1}, TypeError, "version"),
        ({"version": ""}, ValueError, "must not be empty"),
        ({"persist": True}, ValueError, "needs a version"),
        ({"persist": True, "version": "1", "browser": True}, ValueError, "browser"),
        ({"persist": "inline", "version": "1", "browser": True}, ValueError, "browser"),
    ],
)
def test_wrong_database_arguments_are_errors(arguments, error, message):
    with pytest.raises(error, match=message):
        node(**arguments)


@pytest.mark.parametrize(
    ("mode", "annotation", "what"),
    [
        ("file", int, "a float, int, bool, str or pathlib.Path"),
        ("compress", str, "a float, int, bool, str or pathlib.Path"),
    ],
)
def test_db_values_which_do_not_fit_the_type_are_errors(mode, annotation, what):
    def f():
        return None

    f.__annotations__ = {"return": annotation}
    message = f'persist="{mode}" cannot be used for {what}'
    with pytest.raises(ValueError, match=message):
        node(persist=mode, version="1")(f)
    assert plexure.graph()["nodes"] == []


def test_nodes_say_what_their_results_are_stored_as():
    @node(persist=False)
    def plain() -> int:
        return 1

    @node(persist="inline", version="1")
    def number() -> int:
        return 1

    @node(persist="compress", version="1")
    def tree() -> list[int]:
        return []

    @node()
    def other() -> object:
        return 1

    nodes = plexure.graph()["nodes"]
    assert "persist" not in nodes[0] and "persist_mode" not in nodes[0]
    assert nodes[1]["persist_mode"] == "inline" and "stored_as" not in nodes[1]
    assert (nodes[2]["persist_mode"], nodes[2]["stored_as"]) == (
        "compress",
        "structured",
    )
    assert "stored_as" not in nodes[3]


# In a process of their own: numpy before polars, see test_worker.py.
KINDS = """
import numpy as np
import numpy.typing as npt
import polars as pl
import PIL.Image
import plexure
from plexure import image, node

def made(annotation, mode=True, decorate=None):
    def f():
        return None
    f.__annotations__ = {"return": annotation}
    f.__name__ = f"f{len(plexure.graph()['nodes'])}"
    if decorate is not None:
        f = decorate(f)
    node(persist=mode, version="1")(f)
    return plexure.graph()["nodes"][-1].get("stored_as")

assert made(np.ndarray) == "array"
assert made(npt.NDArray) == "array"
assert made(npt.NDArray[np.float32], "inline") == "array"
assert made(pl.DataFrame, "file") == "frame"
assert made(PIL.Image.Image, "compress") == "picture"
assert made(object) is None
picture = image(dims="HxW")
assert made(np.ndarray, "compress", picture) == "array"
for annotation, mode, decorate, what in [
    (pl.DataFrame, "inline", None, "a data frame"),
    (pl.DataFrame, "compress", None, "a data frame"),
    (PIL.Image.Image, "inline", None, "an image"),
    (np.ndarray, "inline", picture, "an image"),
]:
    try:
        made(annotation, mode, decorate)
    except ValueError as error:
        assert str(error).endswith(f'persist="{mode}" cannot be used for {what}'), error
    else:
        raise AssertionError(f"{what} {mode}")
"""


def test_arrays_frames_and_images_are_recognised():
    for module in ("numpy", "polars", "PIL"):
        if importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    subprocess.run([sys.executable, "-c", KINDS], check=True, env=env)


def test_limits_and_choices_of_explicit_parameters():
    scale = Parameter[float]("scale", min=0, max=2.5, step=0.1, default=1)
    text = Parameter[str](min_length=1, max_length=3)
    mode = Parameter[int](choices={"Fast": 1, "Exact": 100}, default=100)
    letters = Parameter[str](choices=["", "a"])
    colour = Parameter[Literal["a", "b"]](default="b")

    @node()
    @bind(a=scale, b=text, c=mode, d=letters, e=colour)
    def f(a: float, b: str, c: int, d: str, e: str) -> int:
        return 0

    parameters = plexure.graph()["parameters"]
    assert [p.get("limits") for p in parameters] == [
        {"min": "0.0", "max": "2.5", "step": "0.1", "default": "1.0"},
        {"min_length": 1, "max_length": 3},
        {
            "choices": [
                {"label": "Fast", "value": "1"},
                {"label": "Exact", "value": "100"},
            ],
            "default": "Exact",
        },
        {"choices": [{"label": "''", "value": ""}, {"label": "a", "value": "a"}]},
        {"default": "b"},
    ]


def test_a_dict_of_choices_takes_its_default_by_key():
    by_key = Parameter[int](choices={"fast": 1, "exact": 2}, default="fast")
    by_value = Parameter[int](choices={"fast": 1, "exact": 2}, default=2)
    text = Parameter[str](choices={"a": "b", "b": "c"}, default="b")
    words = Parameter[str](choices={"one": "uno", "two": "dos"}, default="dos")

    @node()
    @bind(a=by_key, b=by_value, c=text, d=words)
    def f(a: int, b: int, c: str, d: str) -> int:
        return 0

    defaults = [p["limits"]["default"] for p in plexure.graph()["parameters"]]
    # A key wins over the value of another choice.
    assert defaults == ["fast", "exact", "b", "two"]


def test_an_unknown_default_of_a_dict_of_choices_names_the_keys():
    with pytest.raises(ValueError, match=r"not one of the choices \(fast, exact\)"):
        Parameter[int](choices={"fast": 1, "exact": 2}, default="slow")
    with pytest.raises(ValueError, match=r"not one of the choices \(fast, exact\)"):
        Parameter[int](choices={"fast": 1, "exact": 2}, default=3)


def test_parameters_are_in_the_graph_once_bound():
    p = Parameter[int]("p")
    assert plexure.graph()["parameters"] == []

    @node()
    @bind(x=p)
    def f(x: int) -> int:
        return x

    @node()
    @bind(x=p)
    def g(x: int) -> int:
        return x

    assert [q["name"] for q in plexure.graph()["parameters"]] == ["p"]


@pytest.mark.parametrize(
    ("ty", "arguments", "error", "message"),
    [
        (int, {"min": 3, "max": 1}, ValueError, "min must not be more than max"),
        (int, {"step": 0}, ValueError, "step must be positive"),
        (int, {"min": 1.5}, TypeError, "min must be an int"),
        (float, {"max": "1"}, TypeError, "max must be a float"),
        (float, {"min": float("nan")}, ValueError, "NaN"),
        (str, {"min": 1}, TypeError, "min cannot be used"),
        (int, {"min_length": 1}, TypeError, "min_length cannot be used"),
        (str, {"min_length": -1}, ValueError, "must not be negative"),
        (str, {"min_length": 2, "max_length": 1}, ValueError, "min_length must not"),
        (int, {"choices": [1], "min": 0}, TypeError, "cannot be combined"),
        (int, {"choices": [1, 1]}, ValueError, "must be different"),
        (int, {"choices": ["a"]}, TypeError, "a choice must be an int"),
        (int, {"choices": {1: 1}}, TypeError, "keys of choices"),
        (int, {"choices": {1}}, TypeError, "a list or a dict"),
        (Literal["a"], {"choices": ["a"]}, TypeError, "choices cannot be used"),
        (int, {"min": 1, "default": 0}, ValueError, "default: `0` is not at least 1"),
        (int, {"choices": [1], "default": 2}, ValueError, "not one of the choices"),
        (Literal["a"], {"default": "b"}, ValueError, "not a value of"),
        (list, {"default": []}, TypeError, "default cannot be used"),
    ],
)
def test_wrong_limits_are_rejected(ty, arguments, error, message):
    with pytest.raises(error, match=message):
        Parameter[ty](**arguments)


def test_nodes_returning_parameters():
    @node()
    def size() -> int:
        return 3

    @node(cache=True)
    @bind(n=size)
    def threshold(n: int) -> Parameter[float]:
        return Parameter[float](max=n)

    @node()
    def choice() -> "Parameter[Literal['a', 'b']]":
        return Parameter[Literal["a", "b"]]()

    @node()
    @bind(t=threshold, c=choice)
    def select(t: float, c: str) -> str:
        return f"{t} {c}"

    g = plexure.graph()
    assert g["parameters"] == [
        {"id": 0, "ty": "float", "name": "threshold", "source": 1},
        {
            "id": 1,
            "ty": "Literal['a', 'b']",
            "name": "choice",
            "choices": {"options": ["a", "b"], "multiple": False},
            "source": 2,
        },
    ]
    assert by_name(g, "threshold")["returns"] == "Parameter[float]"
    t, c = by_name(g, "select")["inputs"]
    assert t["binding"] == {"kind": "parameter", "parameter": 0}
    assert c["choices"]["options"] == ["a", "b"]
    # Calling it gives the parameter, and adds nothing to the graph.
    assert repr(threshold(3)) == "Parameter[float](max=3.0)"
    assert len(plexure.graph()["parameters"]) == 2


def test_a_node_may_return_none_instead_of_a_parameter():
    @node()
    def channels(n: int) -> Parameter[int] | None:
        return Parameter[int](max=n - 1) if n > 1 else None

    @node()
    def gain() -> Optional[Parameter[float]]:  # noqa: UP045
        return None

    @node()
    @bind(c=channels, g=gain)
    def pick(c: int | None, g: float = 1.0) -> str:
        return f"{c} {g}"

    g = plexure.graph()
    assert [(p["name"], p.get("optional")) for p in g["parameters"]] == [
        ("channels", True),
        ("gain", True),
    ]
    assert by_name(g, "channels")["returns"] == "Parameter[int] | None"
    c, _ = by_name(g, "pick")["inputs"]
    assert c["binding"] == {"kind": "parameter", "parameter": 0}
    assert channels(1) is None


def test_what_is_bound_to_a_parameter_which_may_be_unused_takes_none():
    @node()
    def channels() -> Parameter[int] | None:
        return None

    with pytest.raises(TypeError, match="may return None, so it needs a default"):

        @node()
        @bind(c=channels)
        def strict(c: int) -> int:
            return c

    with pytest.raises(TypeError, match="cannot be decided by `channels`"):

        @node()
        @bind(c=plexure.conditional({1: channels}, channels))
        def decided(c: int | None) -> int:
            return c or 0

    @node()
    @bind(c=plexure.conditional(channels, Parameter[bool]("flag")))
    def branch(c: int | None) -> int:
        return c or 0

    assert [n["name"] for n in plexure.graph()["nodes"]] == ["channels", "branch"]


@pytest.mark.parametrize(
    ("returns", "options", "message"),
    [
        (Parameter, {}, "annotate it with Parameter"),
        (Parameter[list], {}, "annotate it with Parameter"),
        (Parameter[int], {"browser": True}, "cannot have browser"),
        (Parameter[int], {"persist": True, "version": "1"}, "cannot have persist"),
    ],
)
def test_what_nodes_returning_parameters_cannot_be(returns, options, message):
    def f():
        pass

    f.__annotations__ = {"return": returns}
    with pytest.raises((TypeError, ValueError), match=message):
        node(**options)(f)
    assert plexure.graph()["nodes"] == []


def test_select_maps_columns_to_parameters():
    pl = pytest.importorskip("polars")
    sample = plexure.Parameter[int]("sample")

    @plexure.node()
    def limit() -> plexure.Parameter[float]:
        return plexure.Parameter[float]()

    @plexure.node()
    @plexure.select(id=sample)
    @plexure.select(**{"the limit": limit})
    def overview() -> pl.DataFrame:
        return pl.DataFrame()

    g = plexure.graph()
    # A parameter nothing is bound to is part of the graph all the same.
    assert [p["name"] for p in g["parameters"]] == ["limit", "sample"]
    selectors = g["nodes"][1]["select"]
    assert sorted((s["column"], s["parameter"]) for s in selectors) == [
        ("id", 1),
        ("the limit", 0),
    ]


def test_select_refuses_what_cannot_be_selected():
    pl = pytest.importorskip("polars")
    sample = plexure.Parameter[int]("sample")
    other = plexure.Parameter[int]("other")

    @plexure.node()
    @plexure.bind(x=sample)
    def uses(x: int) -> pl.DataFrame:
        return pl.DataFrame()

    before = plexure.graph()

    def refused(match, decorate):
        with pytest.raises((TypeError, ValueError), match=match):
            decorate()
        assert plexure.graph() == before

    def frame() -> pl.DataFrame:
        return pl.DataFrame()

    def downstream(x: pl.DataFrame) -> pl.DataFrame:
        return pl.DataFrame()

    refused(
        "upstream",
        lambda: plexure.node()(
            plexure.bind(x=uses)(plexure.select(id=sample)(downstream))
        ),
    )

    def text() -> str:
        return ""

    refused("data frame", lambda: plexure.node()(plexure.select(id=other)(text)))
    refused(
        "browser",
        lambda: plexure.node(browser=True)(plexure.select(id=other)(frame)),
    )
    refused("can only set", lambda: plexure.select(id=uses))
    refused("can only set", lambda: plexure.select(id=3))
    refused("at least one", lambda: plexure.select())
    refused("already sets", lambda: plexure.select(a=other, b=other))
    refused(
        "more than once",
        lambda: plexure.select(a=other)(plexure.select(a=sample)(frame)),
    )
    refused("before `node`", lambda: plexure.select(id=other)(uses))


def test_select_applies_to_stored_results_of_db_nodes():
    rate = plexure.Parameter[float]("rate")
    baseline = plexure.Parameter[float]("baseline")

    @plexure.node(persist=True, version="1")
    @plexure.bind(r=rate)
    @plexure.select(rate=baseline)
    def experiment(r: float) -> float:
        return r

    assert plexure.graph()["nodes"][0]["select"] == [{"column": "rate", "parameter": 1}]

    # Its own parameters can only be restored, not mapped.
    def again(r: float) -> float:
        return r

    with pytest.raises(ValueError, match="upstream"):
        plexure.node(persist=True, version="1")(
            plexure.bind(r=rate)(plexure.select(result=rate)(again))
        )
    with pytest.raises(TypeError, match="data frame"):

        @plexure.node(cache=True)
        @plexure.select(x=baseline)
        def plain() -> float:
            return 1.0


def test_setters_are_no_data_dependency():
    sample = plexure.Parameter[int]("sample")

    @plexure.node()
    @plexure.bind(choose=plexure.setter(sample))
    def plot(choose: object) -> int:
        return 1

    g = plexure.graph()
    assert [p["name"] for p in g["parameters"]] == ["sample"]
    assert g["nodes"][0]["inputs"][0]["binding"] == {"kind": "setter", "parameter": 0}
    # Called directly, any function can be passed.
    assert plot(print) == 1


def test_setters_refuse_what_cannot_be_set():
    sample = plexure.Parameter[int]("sample")
    other = plexure.Parameter[int]("other")

    @plexure.node()
    @plexure.bind(x=sample)
    def uses(x: int) -> int:
        return x

    before = plexure.graph()

    def sets(choose: object) -> int:
        return 1

    def refused(match, node, *decorators):
        function = sets
        for decorate in decorators:
            function = decorate(function)
        with pytest.raises((TypeError, ValueError), match=match):
            node(function)
        assert plexure.graph() == before

    to = plexure.bind(choose=plexure.setter(other))
    refused("cannot have persist", plexure.node(persist=True, version="1"), to)
    refused("browser", plexure.node(browser=True), to)
    refused("interactive", plexure.node(), to, plexure.plot(interactive=False))
    refused("interactive", plexure.node(), to, plexure.plot(backend="svg"))

    def downstream(x: int, choose: object) -> int:
        return x

    with pytest.raises(ValueError, match="upstream"):
        plexure.node()(plexure.bind(x=uses, choose=plexure.setter(sample))(downstream))
    assert plexure.graph() == before
    with pytest.raises(TypeError, match="can only set"):
        plexure.setter(uses)


def test_browser_nodes_are_not_shown_by_plugins():
    pytest.importorskip("imgui_bundle")
    from plexure.ext.imgui import ImGui

    before = plexure.graph()

    def draw() -> ImGui:
        return ImGui(lambda: None)

    def plain() -> int:
        return 1

    # Browsers run no plugins: what the annotation claims and what `view` says.
    with pytest.raises(ValueError, match="browser.*plugin `imgui`"):
        node(browser=True)(draw)
    with pytest.raises(ValueError, match="browsers have no plugins"):
        node(browser=True)(plexure.view("gstreamer")(plain))
    assert plexure.graph() == before
    # The same nodes are fine where they run on the server.
    node()(draw)
    node()(plexure.view("gstreamer")(plain))


def test_nodes_say_whether_calls_are_confirmed():
    plexure.clear_graph()

    @plexure.node(confirm=True)
    def costly() -> int:
        return 1

    @plexure.node()
    def cheap() -> int:
        return 1

    nodes = plexure.graph()["nodes"]
    assert nodes[0]["confirm"] is True
    assert "confirm" not in nodes[1]


def test_only_confirmed_nodes_may_leave_the_return_annotation_out():
    plexure.clear_graph()

    @plexure.node(confirm=True)
    def action():
        pass

    @plexure.node(confirm=True)
    def annotated() -> None:
        pass

    @plexure.node()
    @plexure.bind(done=action)
    def after(done: None) -> str:
        return "after"

    nodes = plexure.graph()["nodes"]
    assert [n["returns"] for n in nodes] == ["None", "None", "str"]

    def missing():
        pass

    with pytest.raises(TypeError, match="needs a return type annotation"):
        plexure.node()(missing)
    for persist in (True, "file"):
        with pytest.raises(ValueError, match="cannot have persist"):
            plexure.node(confirm=True, persist=persist, version="1")(missing)
    assert len(plexure.graph()["nodes"]) == 3


def test_lazy_nodes_say_what_shows_them():
    plexure.clear_graph()

    @plexure.node(lazy=True)
    def number() -> int:
        return 1

    @plexure.node(lazy=True)
    def items() -> list[int]:
        return [1]

    @plexure.node()
    @plexure.image("HxW")
    def picture() -> object:
        return None

    nodes = plexure.graph()["nodes"]
    assert [n.get("lazy", False) for n in nodes] == [True, True, False]
    assert [n.get("view") for n in nodes] == [None, "value", "image"]

    def choose() -> plexure.Parameter[int]:
        return plexure.Parameter[int]()

    with pytest.raises(ValueError, match="cannot have lazy"):
        plexure.node(lazy=True)(choose)
    assert len(plexure.graph()["nodes"]) == 3


def test_figures_and_frames_have_views_of_their_own():
    pytest.importorskip("polars")
    if importlib.util.find_spec("matplotlib") is None:
        pytest.skip("matplotlib is not installed")
    # In its own process: nixpkgs' numpy crashes when imported after its polars.
    source = """
import matplotlib.figure, polars, plexure

@plexure.node(lazy=True)
def chart() -> matplotlib.figure.Figure: ...

@plexure.node(lazy=True)
def frame() -> polars.DataFrame: ...

print([n["view"] for n in plexure.graph()["nodes"]])
"""
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    command = [sys.executable, "-c", source]
    out = subprocess.run(command, env=env, capture_output=True, text=True, check=True)
    assert out.stdout.strip() == "['plot', 'table']"


def test_parameters_are_made_with_their_type_in_brackets():
    count = plexure.Parameter[int]("count", min=1)
    assert (count.name, count.type) == ("count", "int")
    assert repr(count) == 'Parameter[int]("count", min=1)'
    for arguments in [(), (int,), (int, "count")]:
        with pytest.raises(TypeError, match=r"Parameter\[T\]"):
            plexure.Parameter(*arguments)
    with pytest.raises(TypeError, match="one type"):
        plexure.Parameter[int, str]()


def test_overlays_are_nodes_which_are_no_data_dependency():
    @node()
    def boxes() -> list:
        return []

    @node()
    def more() -> list:
        return []

    @node()
    @plexure.image(overlay=[boxes, more])
    def picture() -> plexure.Image:
        raise NotImplementedError

    found = by_name(plexure.graph(), "picture")
    assert found["overlays"] == [0, 1]
    assert found["returns"] == "plexure.Image"
    assert found["inputs"] == []

    with pytest.raises(TypeError, match="needs dims, overlay or annotate"):
        plexure.image()
    with pytest.raises(TypeError, match="vmin and vmax need dims"):
        plexure.image(vmin=0, overlay=boxes)
    with pytest.raises(TypeError, match="a node or a list of nodes"):
        plexure.image(overlay="boxes")
    with pytest.raises(ValueError, match="more than once"):
        plexure.image(overlay=[boxes, boxes])


def test_rectangles_are_checked():
    rectangle = plexure.Rectangle(1, 2, 3, 4, color="red")
    assert (rectangle.x, rectangle.label) == (1.0, None)
    for arguments, error, message in [
        ((0, 0, -1, 0), ValueError, "negative"),
        ((float("nan"), 0, 1, 1), ValueError, "finite"),
        (("0", 0, 1, 1), TypeError, "number"),
        ((0, 0, 1, 1, 5), TypeError, "label"),
        ((0, 0, 1, 1, None, "reddish"), ValueError, "unknown color"),
    ]:
        with pytest.raises(error, match=message):
            plexure.Rectangle(*arguments)


class Verdict(enum.Enum):
    GOOD = 1
    BAD = 2


def test_points_and_polygons_are_checked():
    assert plexure.Point(1, 2).x == 1.0
    polygon = plexure.Polygon([[0, 0], (1, 0), [0, 1]], label="t")
    assert polygon.points == [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]
    for points, message in [
        ([(0, 0), (1, 1)], "at least three"),
        ([(0, 0), (1, 1), (1,)], "pairs"),
        ([(0, 0), (1, 1), (float("inf"), 0)], "finite"),
    ]:
        with pytest.raises(ValueError, match=message):
            plexure.Polygon(points)


def test_metadata_is_declared_attached_and_queried():
    import polars

    frame = plexure.Parameter[int]("frame")

    @plexure.metadata(keys=[frame], many=True)
    @dataclasses.dataclass
    class Box:
        area: plexure.Rectangle
        verdict: Verdict = Verdict.GOOD
        score: float = 0.5
        seen: bool = True
        note: "str" = ""

    @plexure.metadata(keys=frame)
    @dataclasses.dataclass
    class Quality:
        text: str = "fine"

    @node()
    @plexure.image("HxW", annotate=[Box, Quality])
    @plexure.bind(frame=frame)
    def picture(frame: int) -> object:
        raise NotImplementedError

    # What is in the graph is what it says.
    box, quality = plexure.graph()["metadata"]
    assert (box["name"], box["keys"], box["many"]) == ("Box", [0], True)
    assert box["region"] == {"field": "area", "shape": "rectangle"}
    assert [(f["name"], f["default"]) for f in box["fields"]] == [
        ("verdict", "GOOD"),
        ("score", "0.5"),
        ("seen", "true"),
        ("note", ""),
    ]
    assert (quality["many"], "region" in quality) == (False, False)
    assert by_name(plexure.graph(), "picture")["annotate"] == {"tables": [0, 1]}

    @node()
    @plexure.bind(boxes=plexure.query(Box), quality=plexure.query(Quality))
    def count(boxes: list[Box], quality: Quality | None) -> int:
        return len(boxes)

    @node()
    @plexure.bind(boxes=plexure.query(Box, all=True))
    def everything(boxes: polars.DataFrame) -> int:
        return len(boxes)

    nodes = {n["name"]: n for n in plexure.graph()["nodes"]}
    [boxes, quality] = nodes["count"]["inputs"]
    assert boxes["binding"] == {"kind": "table", "table": 0, "all": False}
    assert quality["binding"] == {"kind": "table", "table": 1, "all": False}
    assert nodes["everything"]["inputs"][0]["binding"]["all"] is True
    assert repr(plexure.query(Box)) == "query(Box)"
    assert repr(plexure.query(Box, all=True)) == "query(Box, all=True)"
    # Only the parameter it is kept by is one, and only for what is not all.
    assert [p["name"] for p in plexure.graph()["parameters"]] == ["frame"]

    def bound_to(annotation, **arguments):
        def use(value: annotation) -> int:
            return 0

        use.__name__ = "use" + str(len(plexure.graph()["nodes"]))
        node()(plexure.bind(value=plexure.query(Box, **arguments))(use))

    for annotation, arguments, why in [
        (list, {}, r"annotated list\[Box\]"),
        (list[Quality], {}, r"annotated list\[Box\]"),
        (list[list[Box]], {}, r"annotated list\[Box\]"),
        (list[Box], {"all": True}, "with all=True"),
    ]:
        with pytest.raises(TypeError, match=why):
            bound_to(annotation, **arguments)
    with pytest.raises(TypeError, match=r"Quality \| None or polars.DataFrame"):

        @node()
        @plexure.bind(quality=plexure.query(Quality))
        def wrong(quality: list[Quality]) -> int:
            return 0


def test_a_table_queried_by_what_edits_it():
    frame = plexure.Parameter[int]("frame")

    @plexure.metadata(keys=[frame], many=True)
    @dataclasses.dataclass
    class Box:
        area: plexure.Rectangle

    @node()
    @plexure.bind(frame=frame)
    def found(frame: int) -> list[Box]:
        return []

    # Takes from what is queried, and edits what that queries: no cycle.
    @node()
    @plexure.image("HxW", annotate=Box)
    @plexure.bind(mine=plexure.query(Box), found=found)
    def picture(mine: list[Box], found: list[Box]) -> object:
        raise NotImplementedError

    g = plexure.graph()
    assert by_name(g, "picture")["annotate"] == {"tables": [0]}
    assert [i["binding"]["kind"] for i in by_name(g, "picture")["inputs"]] == [
        "table",
        "node",
    ]
    # The key is a parameter of the node, though nothing binds it itself.
    assert [p["name"] for p in g["parameters"]] == ["frame"]


def test_metadata_is_checked():
    frame = plexure.Parameter[int]("frame")
    other = plexure.Parameter[int]("other")
    nameless = plexure.Parameter[int]()

    @dataclasses.dataclass
    class Plain:
        a: int

    @dataclasses.dataclass
    class TwoShapes:
        a: plexure.Point
        b: plexure.Rectangle

    @dataclasses.dataclass
    class Listed:
        a: plexure.Point
        b: list

    @dataclasses.dataclass
    class WrongDefault:
        a: plexure.Point
        b: int = None  # pyright: ignore[reportAssignmentType]

    with pytest.raises(TypeError, match="dataclass or a pydantic model"):
        plexure.metadata(keys=[frame])(int)
    for model, why in [
        (TwoShapes, "has 2 fields of"),
        (Listed, "cannot be entered"),
        (WrongDefault, "is not a int"),
    ]:
        with pytest.raises(TypeError, match=why):
            plexure.metadata(keys=[frame])(model)
    with pytest.raises(TypeError, match="made with Parameter"):
        plexure.metadata(keys=["frame"])  # pyright: ignore[reportArgumentType]
    with pytest.raises(ValueError, match="needs a name"):
        plexure.metadata(keys=[nameless])
    with pytest.raises(ValueError, match="more than once"):
        plexure.metadata(keys=[frame, frame])

    # Without keys, a table is one for all values.
    @plexure.metadata(keys=[])
    @dataclasses.dataclass
    class Global:
        a: int = 0

    @plexure.metadata(keys=[frame])
    @dataclasses.dataclass
    class Kept:
        a: int = 0

    with pytest.raises(TypeError, match="decorated with plexure.metadata"):
        plexure.image("HxW", annotate=Plain)
    with pytest.raises(TypeError, match="decorated with plexure.metadata"):
        plexure.image("HxW", annotate=int)
    with pytest.raises(ValueError, match="more than once"):
        plexure.image("HxW", annotate=[Kept, Kept])
    with pytest.raises(TypeError, match="decorated with plexure.metadata"):
        plexure.query(Plain)

    # A subclass is a table of its own only once it is decorated.
    @dataclasses.dataclass
    class Sub(Kept):
        b: int = 1

    with pytest.raises(TypeError, match="decorated with plexure.metadata"):
        plexure.image("HxW", annotate=Sub)
    with pytest.raises(TypeError, match="decorated with plexure.metadata"):
        plexure.query(Sub)
    plexure.metadata(keys=[frame])(Sub)
    plexure.query(Sub)
    with pytest.raises(TypeError, match="has nothing else to say"):
        plexure.query(Kept, "all")
    with pytest.raises(TypeError):
        plexure.image("HxW", annotation_key=[])  # pyright: ignore[reportCallIssue]

    # The parameters it is kept by are those of the node which edits it.
    with pytest.raises(ValueError, match="`frame`, not a parameter upstream"):

        @node()
        @plexure.image("HxW", annotate=Kept)
        def picture() -> object:
            return []

    assert plexure.graph()["nodes"] == []
    assert plexure.graph()["metadata"] == []

    @node()
    @plexure.image("HxW", annotate=[Global, Kept])
    @plexure.bind(frame=frame, other=other)
    def editable(frame: int, other: int) -> object:
        return []

    names = [t["name"] for t in plexure.graph()["metadata"]]
    assert names == ["Global", "Kept"]
    plexure.clear_graph()
    with pytest.raises(ValueError, match="clear_graph"):

        @node()
        @plexure.image("HxW", annotate=Kept)
        @plexure.bind(frame=frame)
        def again(frame: int) -> object:
            return []


def test_nodes_and_parameters_are_documented():
    count = Parameter[int](
        "count",
        description="""
        How **many**:

        - one
        """,
    )
    blank = Parameter[int]("blank", description=" ")

    @node()
    @bind(n=count, m=blank)
    def documented(n: int, m: int) -> int:
        """Counts.

        More about it:

            indented()
        """
        return n

    @node()
    def undocumented() -> Parameter[int]:
        return Parameter[int](description="Returned")

    g = plexure.graph()
    assert g["nodes"][0]["doc"] == "Counts.\n\nMore about it:\n\n    indented()"
    assert g["nodes"][1]["doc"] is None
    assert g["parameters"][0]["limits"] == {"description": "How **many**:\n\n- one"}
    assert "limits" not in g["parameters"][1]
    returned = undocumented()
    assert json.loads(returned._returned("Parameter[int]")) == {  # pyright: ignore[reportAttributeAccessIssue]
        "description": "Returned"
    }
    with pytest.raises(TypeError):
        Parameter[int](description=1)


def test_path_parameters():
    data = Parameter[Path](
        "data", extensions=["csv", ".parquet", ".csv"], default=Path("a.csv")
    )
    out = Parameter[Path]("out", path_type="directory")

    @node()
    @bind(p=data, q=out)
    def read(p: Path, q: Path, r: Path = Path("d/e"), s: str = "x") -> str:
        return f"{p}{q}{r}{s}"

    g = plexure.graph()
    assert [i["ty"] for i in g["nodes"][0]["inputs"]] == ["pathlib.Path"] * 3 + ["str"]
    assert g["nodes"][0]["inputs"][2]["default"]["text"] == "d/e"
    assert [p["limits"] for p in g["parameters"]] == [
        {"default": "a.csv", "extensions": [".csv", ".parquet"]},
        {"path_type": "directory"},
    ]


def test_recent_values_and_search():
    class Colour(enum.Enum):
        RED = 1

    parameters = [
        Parameter[str](keep_recent=True, enable_search=True),
        Parameter[Path](keep_recent=3, default="a"),
        Parameter[str](keep_recent=False, choices=["a"], enable_search=True),
        Parameter[Path](choices=[Path("a")], enable_search=True),
        Parameter[float](choices={"fast": 1.0}, enable_search=True),
        Parameter[Colour](enable_search=True),
        Parameter[Literal["a", "b"]](enable_search=True),
    ]
    for i, parameter in enumerate(parameters):

        def user(value: str) -> str:
            return value

        user.__name__ = f"user{i}"
        node()(bind(value=parameter)(user))

    limits = [p["limits"] for p in plexure.graph()["parameters"]]
    assert limits[0] == {"keep_recent": 20, "enable_search": True}
    assert limits[1] == {"keep_recent": 3, "default": "a"}
    assert "keep_recent" not in limits[2]
    assert all(found["enable_search"] for found in limits[2:])


@pytest.mark.parametrize(
    ("ty", "arguments", "error", "message"),
    [
        (str, {"extensions": [".csv"]}, TypeError, "extensions cannot be used"),
        (str, {"path_type": "file"}, TypeError, "path_type cannot be used"),
        (Path, {"path_type": "folder"}, ValueError, "path_type must be"),
        (Path, {"extensions": []}, ValueError, "must not be empty"),
        (Path, {"extensions": ["*.csv"]}, ValueError, "not an extension"),
        (Path, {"extensions": [1]}, TypeError, "a str or a list"),
        (
            Path,
            {"extensions": [".a"], "path_type": "directory"},
            ValueError,
            "of files",
        ),
        (Path, {"choices": ["a"], "path_type": "file"}, TypeError, "cannot be"),
        (Path, {"extensions": [".a"], "default": "b"}, ValueError, "does not end in"),
        (Path, {"default": 1}, TypeError, "a pathlib.Path or a str"),
        (int, {"keep_recent": True}, TypeError, "keep_recent cannot be used"),
        (str, {"keep_recent": 0}, ValueError, "must be positive"),
        (str, {"keep_recent": "x"}, TypeError, "a bool or an int"),
        (str, {"keep_recent": True, "choices": ["a"]}, TypeError, "cannot be"),
        (str, {"enable_search": True}, TypeError, "enable_search needs"),
        (float, {"choices": [1.0], "enable_search": True}, TypeError, "needs"),
        (Literal[1, 2], {"enable_search": True}, TypeError, "needs"),
    ],
)
def test_wrong_path_and_search_options_are_rejected(ty, arguments, error, message):
    with pytest.raises(error, match=message):
        Parameter[ty](**arguments)


def test_other_classes_called_path_are_no_paths():
    class Path:
        pass

    @node()
    def f(p: Path) -> int:
        return 1

    assert plexure.graph()["nodes"][0]["inputs"][0]["ty"] != "pathlib.Path"


def test_metadata_is_kept_by_a_node_returning_a_parameter():
    @node()
    def sample() -> plexure.Parameter[int]:
        return plexure.Parameter[int](default=0)

    @plexure.metadata(keys=[sample])
    @dataclasses.dataclass
    class Note:
        text: str = ""

    @node()
    @plexure.image("HxW", annotate=Note)
    @plexure.bind(sample=sample)
    def picture(sample: int) -> object:
        raise NotImplementedError

    graph = plexure.graph()
    (table,) = graph["metadata"]
    (parameter,) = [p for p in graph["parameters"] if p["name"] == "sample"]
    assert table["keys"] == [graph["parameters"].index(parameter)]

    @node()
    def plain() -> int:
        return 1

    plexure.metadata(keys=[sample])
    with pytest.raises(TypeError, match="made with Parameter"):
        plexure.metadata(keys=[plain])  # pyright: ignore[reportArgumentType]
    with pytest.raises(ValueError, match="more than once"):
        plexure.metadata(keys=[sample, sample])


def test_a_node_can_be_disabled_in_the_code():
    plexure.clear_graph()

    @plexure.node(disable=True)
    def off() -> int:
        return 1

    @plexure.node()
    def on() -> int:
        return 2

    nodes = plexure.graph()["nodes"]
    assert [n.get("disabled", False) for n in nodes] == [True, False]
    plexure.clear_graph()
