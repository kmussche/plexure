import pathlib
from typing import Literal

import pytest

import plexure


def test_add():
    assert plexure.add(2, 3) == 5


def test_version():
    assert isinstance(plexure.version(), str)


def test_track_file_returns_the_path_outside_a_node():
    path = pathlib.Path("data/table.csv")
    assert plexure.track_file("data/table.csv") == path
    assert plexure.track_file(path, watch=False) == path


def test_a_node_is_tracked_by_value_if_that_can_be_compared():
    @plexure.node(tracked_by="value", pure=False)
    def load() -> dict:
        return {}

    @plexure.node(tracked_by="value")
    def color() -> Literal["red", "blue"]:
        return "red"

    @plexure.node(tracked_by="inputs")
    def plain() -> int:
        return 1

    nodes = plexure.graph()["nodes"]
    assert [node.get("by_value", False) for node in nodes] == [True, True, False]

    with pytest.raises(TypeError, match="tracked_by"):

        @plexure.node(tracked_by="value")
        def thing() -> object:
            return object()

    with pytest.raises(ValueError, match="tracked_by"):

        @plexure.node(tracked_by="value")
        def limits() -> plexure.Parameter[int]:
            return plexure.Parameter[int](max=3)

    with pytest.raises(ValueError, match='"inputs" or "value"'):
        plexure.node(tracked_by="params")  # pyright: ignore[reportArgumentType]
    assert len(plexure.graph()["nodes"]) == 3


def test_pure_is_noted_and_cannot_be_persisted():
    plexure.clear_graph()

    @plexure.node(pure=False)
    def now() -> float:
        return 0.0

    assert plexure.graph()["nodes"][0]["impure"] is True
    with pytest.raises(ValueError, match="pure=False"):
        plexure.node(pure=False, persist=True, version="1")
