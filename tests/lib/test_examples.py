import runpy
from pathlib import Path

import pytest

import plexure

EXAMPLES = Path(__file__).parents[2] / "examples"


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_basic_example_builds_a_valid_graph():
    plexure.clear_graph()
    runpy.run_path(str(EXAMPLES / "basic.py"), run_name="example")
    g = plexure.graph()
    assert [n["name"] for n in g["nodes"]] == ["compute", "answer", "foo", "bar", "baz"]
    assert len(g["parameters"]) == 1
    plexure.clear_graph()
