import pathlib

import pytest

import plexure


def test_add():
    assert plexure.add(2, 3) == 5


def test_version():
    assert isinstance(plexure.version(), str)


def test_a_file_is_a_parameter_named_after_it():
    plexure.clear_graph()
    data = plexure.file("data/table.csv")

    @plexure.node()
    @plexure.bind(path=data)
    def read(path: pathlib.Path) -> str:
        return path.read_text()

    (parameter,) = plexure.graph()["parameters"]
    assert parameter["name"] == "data/table.csv"
    assert parameter["ty"] == "pathlib.Path"


def test_pure_is_noted_and_cannot_be_persisted():
    plexure.clear_graph()

    @plexure.node(pure=False)
    def now() -> float:
        return 0.0

    assert plexure.graph()["nodes"][0]["impure"] is True
    with pytest.raises(ValueError, match="pure=False"):
        plexure.node(pure=False, persist=True, version="1")
