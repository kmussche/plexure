import importlib.util
import json
import os
import runpy
import subprocess
import sys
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
    assert [n["name"] for n in g["nodes"]] == [
        "compute",
        "answer",
        "foo",
        "bar",
        "baz",
        "table",
        "summary",
    ]
    assert len(g["parameters"]) == 1
    assert g["nodes"][-2]["returns"] == "polars.DataFrame"
    count = g["nodes"][-1]["inputs"][0]
    assert count["transform"] == {"text": "lambda df: df.height"}
    plexure.clear_graph()


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_images_example_declares_how_to_show_its_arrays():
    for module in ["numpy", "PIL"]:
        if importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")
    # In its own process: nixpkgs' numpy crashes when imported after its polars.
    source = (
        "import json, runpy, sys, plexure; "
        "runpy.run_path(sys.argv[1], run_name='example'); "
        "print(json.dumps(plexure.graph()))"
    )
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    command = [sys.executable, "-c", source, str(EXAMPLES / "images.py")]
    nodes = json.loads(subprocess.check_output(command, env=env))["nodes"]
    assert [n["name"] for n in nodes] == ["gradient", "waves", "labelled"]
    assert [n.get("image", {}).get("dims") for n in nodes] == [
        "HxWx3",
        "Bx1xHxW",
        None,
    ]
    assert nodes[2]["returns"] == "PIL.Image.Image"


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_plots_example_declares_matplotlib_and_plotnine_plots():
    for module in ["matplotlib", "plotnine"]:
        if importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")
    source = (
        "import json, runpy, sys, plexure; "
        "runpy.run_path(sys.argv[1], run_name='example'); "
        "print(json.dumps(plexure.graph()))"
    )
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    command = [sys.executable, "-c", source, str(EXAMPLES / "plots.py")]
    nodes = json.loads(subprocess.check_output(command, env=env))["nodes"]
    returns = {n["name"]: n["returns"] for n in nodes}
    assert returns["curves"] == "matplotlib.figure.Figure"
    assert returns["lines"] == returns["scatter"] == "plotnine.ggplot"
    assert returns["overview"] == "plotnine.Compose"


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_arrays_example_returns_arrays_which_are_tables():
    if importlib.util.find_spec("numpy") is None:
        pytest.skip("numpy is not installed")
    source = (
        "import json, runpy, sys, plexure; "
        "runpy.run_path(sys.argv[1], run_name='example'); "
        "print(json.dumps(plexure.graph()))"
    )
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    command = [sys.executable, "-c", source, str(EXAMPLES / "arrays.py")]
    nodes = json.loads(subprocess.check_output(command, env=env))["nodes"]
    assert [n["name"] for n in nodes] == [
        "signal",
        "multiplication",
        "windows",
        "volumes",
        "volume",
        "results",
    ]
    assert [n.get("view") for n in nodes] == ["table"] * 5 + ["value"]


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_conditional_example_binds_inputs_to_one_of_several_sources():
    plexure.clear_graph()
    runpy.run_path(str(EXAMPLES / "conditional.py"), run_name="example")
    g = plexure.graph()
    by_name = {n["name"]: n for n in g["nodes"]}
    pi = {i["name"]: i["binding"] for i in by_name["pi"]["inputs"]}
    assert [b["label"] for b in pi["estimate"]["branches"]] == ["quick", "exact"]
    assert [b["label"] for b in pi["factor"]["branches"]] == ["true"]
    compared = by_name["compared"]["inputs"][0]
    assert compared["choices"]["options"] == ["quick", "exact", "3.0"]
    plexure.clear_graph()


@pytest.mark.skipif(not EXAMPLES.is_dir(), reason="examples not available")
def test_jobs_example_declares_jobs_without_problems():
    pytest.importorskip("numpy")
    plexure.clear_graph()
    runpy.run_path(str(EXAMPLES / "jobs.py"), run_name="example")
    found = {each["job"]["name"]: each for each in plexure.jobs()}
    assert list(found) == ["energy", "pictures", "tables"]
    assert not any(each.get("problems") for each in found.values())
    energy, pictures = found["energy"]["job"], found["pictures"]["job"]
    assert energy["automatic"] and energy["parallel"] == 2
    assert [a["values"]["kind"] for a in energy["axes"]] == ["all_choices", "range"]
    assert not pictures["automatic"]
    assert pictures["exports"][0]["path"] == "{window}/f{frequency}/{node}.png"
    plexure.clear_graph()
