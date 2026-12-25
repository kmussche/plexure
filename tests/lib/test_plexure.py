import pathlib

import pytest

import plexure


def test_add():
    assert plexure.add(2, 3) == 5


def test_version():
    assert isinstance(plexure.version(), str)


def test_track_file_returns_the_path_outside_a_node():
    assert plexure.track_file("data/table.csv") == pathlib.Path("data/table.csv")


def test_pure_is_noted_and_cannot_be_persisted():
    plexure.clear_graph()

    @plexure.node(pure=False)
    def now() -> float:
        return 0.0

    assert plexure.graph()["nodes"][0]["impure"] is True
    with pytest.raises(ValueError, match="pure=False"):
        plexure.node(pure=False, persist=True, version="1")
