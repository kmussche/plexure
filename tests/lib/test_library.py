"""Libraries of nodes (``plexure.library``) and ``with_inputs``."""

import importlib
import subprocess
import sys
import textwrap
from pathlib import Path

import pytest

import plexure

LIBRARY = """
    import plexure

    plexure.library()

    calls = []
    factor = plexure.Parameter[float]("factor", default=2.0)


    @plexure.node()
    @plexure.bind(data=plexure.Input(), factor=factor)
    def scaled(data: int, factor: float) -> float:
        return data * factor


    @plexure.node()
    @plexure.bind(value=scaled)
    def shifted(value: float, by: int = 1) -> float:
        return value + by


    @plexure.node()
    def unused() -> int:
        return 0
"""


@pytest.fixture
def modules(tmp_path, monkeypatch):
    """Writes modules and imports them."""
    plexure.clear_graph()
    monkeypatch.syspath_prepend(str(tmp_path))
    before = set(sys.modules)

    def make(name, source):
        (tmp_path / f"{name}.py").write_text(textwrap.dedent(source))
        importlib.invalidate_caches()
        return importlib.import_module(name)

    yield make
    for name in set(sys.modules) - before:
        if str(getattr(sys.modules[name], "__file__", "")).startswith(str(tmp_path)):
            del sys.modules[name]
    plexure.clear_graph()


def names():
    return [node["name"] for node in plexure.graph()["nodes"]]


def bindings(name):
    node = next(n for n in plexure.graph()["nodes"] if n["name"] == name)
    ids = [n["name"] for n in plexure.graph()["nodes"]]
    return {
        i["name"]: ids[i["binding"]["node"]]
        if i["binding"]["kind"] == "node"
        else i["binding"]["kind"]
        for i in node["inputs"]
    }


@plexure.node()
def load() -> int:
    return 1


def recorded():
    @plexure.node()
    def record() -> int:
        return 3

    @plexure.node()
    def other() -> int:
        return 4

    return record, other


def test_a_library_adds_nothing_until_used(modules):
    lib = modules("plx_signal", LIBRARY)
    record, _ = recorded()
    assert names() == ["record", "other"]
    assert lib.shifted.name == "plx_signal.shifted"
    # It is still the function.
    assert lib.scaled(2, 3.0) == 6.0

    used = lib.shifted.with_inputs(data=record)
    assert used.name == "plx_signal.shifted"
    assert names() == ["record", "other", "plx_signal.scaled", "plx_signal.shifted"]
    assert bindings("plx_signal.scaled") == {"data": "record", "factor": "parameter"}


def test_uses_share_what_they_take_alike(modules):
    lib = modules("plx_signal", LIBRARY)
    record, other = recorded()
    lib.shifted.with_inputs(data=record)
    with pytest.raises(ValueError, match="pass name="):
        lib.shifted.with_inputs(data=record)
    lib.shifted.with_inputs(data=record, name="again")
    assert names()[2:] == ["plx_signal.scaled", "plx_signal.shifted", "again"]
    assert bindings("again")["value"] == "plx_signal.scaled"

    # Another connection upstream needs a copy, named after the use.
    with pytest.raises(ValueError, match="pass name="):
        lib.scaled.with_inputs(data=other)
    with pytest.raises(ValueError, match="in the graph already"):
        lib.shifted.with_inputs(data=other)
    lib.shifted.with_inputs(data=other, name="second")
    assert names()[5:] == ["second.scaled", "second"]
    assert bindings("second.scaled")["data"] == "other"


def test_using_what_came_with_another_use_is_that_node(modules):
    lib = modules("plx_signal", LIBRARY)
    record, _ = recorded()
    lib.shifted.with_inputs(data=record)
    scaled = lib.scaled.with_inputs(data=record)
    assert scaled.name == "plx_signal.scaled"
    assert len(names()) == 4
    # Used now, so a second use is one.
    with pytest.raises(ValueError, match="pass name="):
        lib.scaled.with_inputs(data=record)


def test_inputs_not_connected_and_wrong_ones(modules):
    lib = modules("plx_signal", LIBRARY)
    lib.shifted.with_inputs()
    assert bindings("plx_signal.scaled")["data"] == "unconnected"
    with pytest.raises(TypeError, match="no input `missing` to connect"):
        lib.shifted.with_inputs(missing=plexure.Input(), name="x")
    with pytest.raises(ValueError, match="cannot be called"):
        lib.shifted.with_inputs(name="a=b")


def test_a_library_node_is_not_bound_as_it_is(modules):
    lib = modules("plx_signal", LIBRARY)

    def use(x: float) -> float:
        return x

    with pytest.raises(ValueError, match=r"with_inputs"):
        plexure.node()(plexure.bind(x=lib.scaled)(use))
    assert names() == []


def test_names_are_unique(modules):
    def same() -> int:
        return 1

    plexure.node()(same)
    with pytest.raises(ValueError, match="two nodes are called `same`"):
        plexure.node()(same)
    assert names() == ["same"]


def test_a_node_of_a_file_is_used_again_with_a_name(modules):
    record, other = recorded()

    @plexure.node()
    @plexure.bind(x=record)
    def double(x: int) -> int:
        return 2 * x

    with pytest.raises(ValueError, match="pass name="):
        double.with_inputs(x=other)
    assert double.with_inputs(x=other, name="double_other").name == "double_other"
    assert bindings("double_other") == {"x": "other"}
    assert bindings("double") == {"x": "record"}


def test_a_library_uses_another(modules):
    modules("plx_signal", LIBRARY)
    outer = modules(
        "plx_outer",
        """
        import plexure
        import plx_signal

        plexure.library()


        @plexure.node()
        @plexure.bind(data=plexure.Input())
        def rounded(data: int) -> int:
            return data


        stage = plx_signal.shifted.with_inputs(data=rounded, name="stage")


        @plexure.node()
        @plexure.bind(x=stage, factor=plexure.override(stage, factor=3.0))
        def both(x: float, factor: float) -> float:
            return x + factor
        """,
    )
    assert names() == []
    record, _ = recorded()
    outer.both.with_inputs(data=record)
    assert names()[2:] == [
        "plx_outer.rounded",
        "plx_signal.scaled",
        "stage",
        "plx_outer.both",
    ]
    assert bindings("plx_outer.rounded") == {"data": "record"}


def test_library_comes_first(modules):
    with pytest.raises(ValueError, match="before the first node"):
        modules(
            "plx_late",
            """
            import plexure


            @plexure.node()
            def early() -> int:
                return 1


            plexure.library()
            """,
        )


def test_a_library_is_not_opened_by_itself(tmp_path):
    script = tmp_path / "plx_alone.py"
    script.write_text(textwrap.dedent(LIBRARY))
    # As the worker does it.
    result = subprocess.run(
        [sys.executable, "-m", "plexure._worker", str(script)],
        env={"PYTHONPATH": str(Path(plexure.__file__).parents[1])},
        input="",
        capture_output=True,
        text=True,
        timeout=60,
        check=False,
    )
    assert "is a library of nodes" in result.stdout + result.stderr


def test_browsers_get_the_sources_of_installed_libraries(modules, tmp_path):
    from plexure import _worker

    modules("plx_signal", LIBRARY)
    elsewhere = tmp_path / "project"
    elsewhere.mkdir()
    script = elsewhere / "app.py"
    script.write_text("")
    assert "plx_signal.py" in _worker._library_sources(script)
    # Beside the script it is among the script's own files.
    assert "plx_signal.py" not in _worker._library_sources(tmp_path / "app.py")


def test_history_of_a_library_node_needs_persist(modules):
    lib = modules(
        "plx_history",
        """
        import plexure

        plexure.library()


        @plexure.node()
        def plain() -> int:
            return 1


        @plexure.node()
        @plexure.bind(seen=plexure.query(plain))
        def over(seen: object) -> int:
            return 1
        """,
    )
    with pytest.raises(ValueError, match="have a history"):
        lib.over.with_inputs()
