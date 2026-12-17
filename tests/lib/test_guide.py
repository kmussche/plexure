"""The examples of the user documentation that ships with plexure run as written."""

import importlib.util
import json
import os
import re
import subprocess
import sys
from pathlib import Path

import pytest

import plexure

GUIDE = Path(plexure.__file__).with_name("guide.md").read_text()
EXAMPLES = re.findall(r"^```python\n(.*?)^```$", GUIDE, re.MULTILINE | re.DOTALL)
# Libraries of nodes among them, by the file name their first line says.
LIBRARIES = {
    named[1]: source
    for source in EXAMPLES
    if (named := re.match(r"# (\w+\.py)\n", source)) and "plexure.library()" in source
}
# What the examples may need, which Plexure itself does not.
OPTIONAL = {
    "numpy": "numpy",
    "polars": "polars",
    "matplotlib": "matplotlib",
    "plotnine": "plotnine",
    "imgui_bundle": "imgui_bundle",
    "plexure.ext.gstreamer": "gi",
}


def test_every_example_is_tested():
    assert len(EXAMPLES) == GUIDE.count("```python") >= 5


def no_results(node):
    """What a query of ``node`` gets while nothing is stored, as far as the
    examples need: its inputs are all implicit parameters."""
    types = {"float": "Float64", "int": "Int64", "bool": "Boolean", "str": "String"}
    columns = [(i["name"], i["ty"]) for i in node["inputs"]]
    columns.append(("result", node["returns"]))
    return {
        "columns": [{"name": name, "dtype": types[ty]} for name, ty in columns],
        "values": [[] for _ in columns],
    }


def no_records(graph, table):
    """The columns of the records of a table of metadata while there are none, as
    far as the examples need: the keys, the shape, and the fields."""
    types = {"float": "Float64", "int": "Int64", "bool": "Boolean", "str": "String"}
    table = graph["metadata"][table]
    columns = []
    for parameter in table["keys"]:
        parameter = graph["parameters"][parameter]
        columns.append((parameter["name"], types[parameter["ty"]]))
    shape = table.get("region", {}).get("shape")
    if shape == "rectangle":
        columns += [(name, "Float64") for name in "xywh"]
    elif shape == "point":
        columns += [(name, "Float64") for name in "xy"]
    elif shape == "polygon":
        columns += [("points", "Points")]
    if shape:
        columns += [("label", "String"), ("color", "String")]
    columns += [
        (field["name"], types.get(field["ty"], "String"))
        for field in table.get("fields", [])
    ]
    return {
        "columns": [{"name": name, "dtype": dtype} for name, dtype in columns],
        "values": [[] for _ in columns],
    }


def compute_every_node(path):
    """Runs every node of the file in a worker, with what the examples need given
    to their inputs; returns what the worker said of the graph."""
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    worker = subprocess.Popen(
        [sys.executable, "-m", "plexure._worker", str(path)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        text=True,
        env=env,
    )
    try:
        loaded = json.loads(worker.stdout.readline())
        assert loaded["event"] == "loaded", loaded
        graph = loaded["graph"]
        assert graph["nodes"]
        parameters = graph["parameters"]
        # What the nodes defining parameters returned, by node.
        returned = {}
        for run, node in enumerate(graph["nodes"]):
            args = []
            for input in node["inputs"]:
                binding = input["binding"]
                if binding["kind"] == "node":
                    # Run ids are the node ids here.
                    args.append(
                        {
                            "kind": "result",
                            "name": input["name"],
                            "run": binding["node"],
                        }
                    )
                elif binding["kind"] in ("progress", "cancel", "run"):
                    args.append({"kind": binding["kind"], "name": input["name"]})
                elif binding["kind"] == "parameters":
                    args.append(
                        {"kind": "parameters", "name": input["name"], "values": []}
                    )
                elif binding["kind"] == "setter":
                    parameter = parameters[binding["parameter"]]
                    args.append(
                        {
                            "kind": "setter",
                            "name": input["name"],
                            "parameter": binding["parameter"],
                            "ty": parameter["ty"],
                            "choices": parameter.get("choices"),
                        }
                    )
                elif binding["kind"] == "query" and binding["what"] == "history":
                    data = no_results(graph["nodes"][binding["node"]])
                    args.append(
                        {"kind": "history", "name": input["name"], "data": data}
                    )
                elif binding["kind"] == "table":
                    table = graph["metadata"][binding["table"]]
                    if input["ty"] == "polars.DataFrame":
                        form = "frame"
                    elif not table["many"]:
                        form = "one"
                    else:
                        form = "list"
                    args.append(
                        {
                            "kind": "annotations",
                            "name": input["name"],
                            "form": form,
                            "data": no_records(graph, binding["table"]),
                        }
                    )
                elif binding["kind"] == "conditional":
                    # The first branch, whatever chooses it.
                    source = binding["branches"][0]["source"]
                    name = input["name"]
                    if source["kind"] == "node":
                        run = source["node"]
                        args.append({"kind": "result", "name": name, "run": run})
                    elif source["kind"] == "constant":
                        args.append({"kind": "constant", "name": name, "index": 0})
                    else:
                        parameter = parameters[source["parameter"]]
                        args.append(
                            {
                                "kind": "value",
                                "name": name,
                                "ty": parameter["ty"],
                                "text": "2",
                            }
                        )
                elif binding["kind"] == "parameter":
                    parameter = parameters[binding["parameter"]]
                    source = parameter.get("source")
                    if source is not None and returned[source] is None:
                        # Its node returned None: not used, so given nothing.
                        args.append({"kind": "absent", "name": input["name"]})
                        continue
                    limits = (
                        parameter.get("limits", {})
                        if source is None
                        else returned[source]
                    )
                    choices = parameter.get("choices")
                    if choices is not None:
                        # An enum or Literal: by the place of its default.
                        options = choices["options"]
                        default = limits.get("default")
                        index = options.index(default) if default in options else 0
                        args.append(
                            {
                                "kind": "choice",
                                "name": input["name"],
                                "indices": [index],
                                "multiple": choices.get("multiple", False),
                            }
                        )
                        continue
                    text = limits.get("default", "2")
                    # Of choices, the value and not the label is passed.
                    for choice in limits.get("choices", []):
                        if choice["label"] == text:
                            text = choice["value"]
                    args.append(
                        {
                            "kind": "value",
                            "name": input["name"],
                            "ty": parameter["ty"],
                            "text": text,
                        }
                    )
                elif input.get("default") is None:
                    # A parameter to fill in: here only floats.
                    args.append(
                        {
                            "kind": "value",
                            "name": input["name"],
                            "ty": "float",
                            "text": "2",
                        }
                    )
            request = {"op": "run", "run": run, "node": node["id"], "args": args}
            worker.stdin.write(json.dumps(request) + "\n")
            worker.stdin.flush()
            event = json.loads(worker.stdout.readline())
            # What the examples log comes first.
            while event["event"] in ("log", "progress"):
                event = json.loads(worker.stdout.readline())
            assert event["event"] == "done", (node["name"], event)
            returned[node["id"]] = event["output"].get("parameter")
            assert not event["output"]["mismatch"], (node["name"], event)
            assert "image_error" not in event["output"], (node["name"], event)
        return graph
    finally:
        worker.kill()
        worker.wait()


@pytest.mark.parametrize("source", EXAMPLES)
def test_the_example_computes_every_node(source, tmp_path):
    for needle, module in OPTIONAL.items():
        # Not imported here: only the worker does (see test_worker.require).
        if needle in source and importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")
    if source in LIBRARIES.values():
        pytest.skip("a library of nodes is not opened by itself")
    for name, library in LIBRARIES.items():
        (tmp_path / name).write_text(library)
    script = tmp_path / "example.py"
    script.write_text(source)
    compute_every_node(script)


EXAMPLES_DIR = Path(__file__).parents[2] / "examples"


@pytest.mark.skipif(not EXAMPLES_DIR.is_dir(), reason="examples not available")
@pytest.mark.parametrize("name", ["annotations.py", "proposals.py"])
def test_the_examples_of_metadata_compute_every_node(name):
    # Not imported here: only the worker does (see test_worker.require).
    for module in ["numpy", "polars"]:
        if importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")
    compute_every_node(EXAMPLES_DIR / name)
