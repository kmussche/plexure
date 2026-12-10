"""Jobs declared in the code with `plexure.job`: what the worker reports of them."""

import enum
import pathlib

import pytest

import plexure
from plexure import ALL, RECENT, Export, Parameter, Range, bind, job, node


@pytest.fixture(autouse=True)
def fresh_graph():
    plexure.clear_graph()
    yield
    plexure.clear_graph()


class Method(enum.Enum):
    FFT = "fft"
    DIRECT = "direct"


def declared() -> dict[str, dict]:
    """By name (the first of those with one), with the problems always there."""
    found: dict[str, dict] = {}
    for each in plexure.jobs():
        each.setdefault("problems", [])
        found.setdefault(each["job"]["name"], each)
    return found


@pytest.fixture
def nodes():
    method = Parameter[Method]("method", default=Method.FFT)
    frequency = Parameter[float]("frequency", default=1.0)
    recent = Parameter[str]("tag", keep_recent=True)

    @node(cache=True)
    @bind(method=method, frequency=frequency, tag=recent)
    def spectrum(method: Method, frequency: float, tag: str = "a") -> int:
        return 1

    @node(persist=True, version="1")
    @bind(x=spectrum)
    def summary(x: int, count: int = 3) -> int:
        return x

    @node()
    @plexure.image(dims="HxW")
    def picture() -> int:  # pyright: ignore[reportReturnType]
        return 1

    return {
        "method": method,
        "frequency": frequency,
        "tag": recent,
        "spectrum": spectrum,
        "summary": summary,
        "picture": picture,
    }


def test_a_job_of_each_kind_of_axis(nodes):
    job(
        "spectra",
        targets=[nodes["spectrum"], nodes["summary"]],
        confirmed=nodes["summary"],
        axes={
            nodes["method"]: ALL,
            nodes["frequency"]: Range(1, 5, 2),
            "tag": RECENT,
            "summary.count": [1, 2, 2],
        },
        automatic=True,
        parallel=2,
    )
    found = declared()["spectra"]
    assert found["problems"] == []
    spec = found["job"]
    assert spec["targets"] == ["spectrum", "summary"]
    assert spec["confirmed"] == ["summary"]
    assert spec["automatic"] is True
    assert spec["parallel"] == 2
    axes = {a["label"]: a for a in spec["axes"]}
    assert list(axes) == ["method", "frequency", "tag", "summary.count"]
    assert axes["method"]["ty"] == "Method"
    assert axes["method"]["values"] == {"kind": "all_choices"}
    assert axes["frequency"]["ty"] == "float"
    assert axes["frequency"]["values"] == {
        "kind": "range",
        "start": "1",
        "stop": "5",
        "step": "2",
    }
    assert axes["tag"]["values"] == {"kind": "recent"}
    assert axes["summary.count"]["ty"] == "int"
    assert axes["summary.count"]["values"] == {
        "kind": "list",
        "values": ["1", "2", "2"],
    }


def test_enum_members_are_given_by_name(nodes):
    job(
        "by-member",
        targets=nodes["spectrum"],
        axes={nodes["method"]: [Method.DIRECT, "FFT"], "frequency": [0.5, 2]},
    )
    spec = declared()["by-member"]["job"]
    assert declared()["by-member"]["problems"] == []
    values = {a["label"]: a["values"]["values"] for a in spec["axes"]}
    assert values == {"method": ["DIRECT", "FFT"], "frequency": ["0.5", "2"]}


def test_a_node_defining_a_parameter_names_it():
    @node()
    def level() -> Parameter[int]:
        return Parameter[int](default=3)

    @node(cache=True)
    @bind(level=level)
    def use(level: int) -> int:
        return level

    job("levels", targets=[use], axes={level: [1, 2]})
    found = declared()["levels"]
    assert found["problems"] == []
    assert found["job"]["axes"][0]["label"] == "level"


def test_exports_by_path_and_by_export(nodes):
    job(
        "pictures",
        targets=[nodes["picture"], nodes["summary"]],
        exports={
            nodes["picture"]: "{node}.png",
            nodes["summary"]: Export("big/{node}.svg", width=800, height=600),
        },
        base=pathlib.Path("out"),
    )
    found = declared()["pictures"]
    spec = found["job"]
    assert spec["base"] == "out"
    assert spec["exports"][0] == {"node": "picture", "path": "{node}.png"}
    plot = spec["exports"][1]["plot"]
    assert plot["backend"] == "agg"
    assert (plot["size"]["width"], plot["size"]["height"]) == (800, 600)
    assert spec["exports"][1]["path"] == "big/{node}.svg"


def test_an_empty_path_is_the_default(nodes):
    job("default", targets=[nodes["picture"]], exports={nodes["picture"]: ""})
    assert declared()["default"]["job"]["exports"][0]["path"] == ""


def test_problems_are_shown_on_the_job_not_raised(nodes):
    def not_a_node() -> int:
        return 1

    unbound = Parameter[int]("never_bound")
    job("a", targets=[not_a_node, nodes["spectrum"]])
    job("b", targets=[nodes["spectrum"]], axes={"nothing": [1]})
    job("c", targets=[nodes["spectrum"]], axes={unbound: [1]})
    job("d", targets=[nodes["spectrum"]], axes={nodes["frequency"]: ["fast", 2.5]})
    job("e", targets=[nodes["spectrum"]], axes={nodes["frequency"]: [{}]})
    job("f", targets=[nodes["spectrum"]], exports={not_a_node: "x.png"})
    job("a", targets=[nodes["spectrum"]])
    found = declared()
    assert any("not a node" in p for p in found["a"]["problems"])
    assert any("no parameter `nothing`" in p for p in found["b"]["problems"])
    assert any("bound to no input" in p for p in found["c"]["problems"])
    # A string is entered as typed: the core says if it does not fit.
    assert found["d"]["problems"] == []
    assert found["d"]["job"]["axes"][0]["values"]["values"] == ["fast", "2.5"]
    assert any("cannot be {}" in p for p in found["e"]["problems"])
    assert any("not a node" in p for p in found["f"]["problems"])
    # Of the two named `a`, the second says so; only the first is found by name.
    twice = [each for each in plexure.jobs() if each["job"]["name"] == "a"]
    assert len(twice) == 2
    assert not any("another job" in p for p in twice[0]["problems"])
    assert any("another job" in p for p in twice[1]["problems"])


def test_wrong_arguments_raise(nodes):
    spectrum = nodes["spectrum"]
    with pytest.raises(ValueError, match="needs a name"):
        job("  ", targets=[spectrum])
    with pytest.raises(ValueError, match="at least 1"):
        job("x", targets=[spectrum], parallel=0)
    with pytest.raises(TypeError, match="list of nodes"):
        job("x", targets="spectrum")  # pyright: ignore[reportArgumentType]
    with pytest.raises(TypeError, match="the values of an axis"):
        job("x", targets=[spectrum], axes={"frequency": 3})  # pyright: ignore[reportArgumentType]
    with pytest.raises(TypeError, match="an export is a path"):
        job("x", targets=[spectrum], exports={spectrum: 3})  # pyright: ignore[reportArgumentType]
    with pytest.raises(ValueError, match="both a width and a height"):
        Export("a.png", width=100)
    with pytest.raises(ValueError, match="pixels"):
        Export("a.png", width=1, height=100)
    assert plexure.jobs() == []


def test_clear_graph_drops_them(nodes):
    job("gone", targets=[nodes["spectrum"]])
    assert list(declared()) == ["gone"]
    plexure.clear_graph()
    assert plexure.jobs() == []


def test_reprs():
    assert repr(Range(1, 5, 2)) == "plexure.Range(1, 5, 2)"
    assert repr(ALL) == "plexure.ALL"
    assert repr(RECENT) == "plexure.RECENT"
    assert repr(Export("a.png", width=100, height=80)) == (
        "plexure.Export('a.png', width=100, height=80)"
    )
