import runpy
from pathlib import Path

import pytest

import plexure

EXAMPLES = Path(__file__).parents[2] / "examples"


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_basic_example_builds_a_valid_graph():
    pytest.importorskip("polars")
    plexure.clear_graph()
    runpy.run_path(str(EXAMPLES / "basic.py"), run_name="example")
    g = plexure.graph()
    assert [n["name"] for n in g["nodes"]] == ["compute", "answer", "foo", "bar", "baz", "table"]
    assert len(g["parameters"]) == 1
    assert g["nodes"][-1]["returns"] == "polars.DataFrame"
    plexure.clear_graph()
