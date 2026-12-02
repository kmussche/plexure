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
# What the examples may need, which plexure itself does not.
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


def no_annotations(graph, node, layer):
    """The columns of the annotations of ``node`` while nothing is drawn, as far as
    the examples need: rectangles, and explicit parameters where those are said."""
    types = {"float": "Float64", "int": "Int64", "bool": "Boolean", "str": "String"}
    annotate = node["annotate"]
    key = annotate.get("key", [])
    keys = [graph["parameters"][k["parameter"]] for k in key]
    columns = [(p["name"], types[p["ty"]]) for p in keys]
    columns += [(name, "Float64") for name in "xywh"]
    columns += [("label", "String"), ("color", "String")]
    fields = annotate["layers"][layer].get("fields", [])
    columns += [(f["name"], types.get(f["ty"], "String")) for f in fields]
    return {
        "columns": [{"name": name, "dtype": dtype} for name, dtype in columns],
        "values": [[] for _ in columns],
    }


@pytest.mark.parametrize("source", EXAMPLES)
def test_the_example_computes_every_node(source, tmp_path):
    for needle, module in OPTIONAL.items():
        # Not imported here: only the worker does (see test_worker.require).
        if needle in source and importlib.util.find_spec(module) is None:
            pytest.skip(f"{module} is not installed")
    script = tmp_path / "example.py"
    script.write_text(source)
    env = {**os.environ, "PYTHONPATH": str(Path(plexure.__file__).parents[1])}
    worker = subprocess.Popen(
        [sys.executable, "-m", "plexure._worker", str(script)],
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
                elif binding["kind"] in ("progress", "cancel"):
                    args.append({"kind": binding["kind"], "name": input["name"]})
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
                elif binding["kind"] == "query":
                    form = "frame" if input["ty"] == "polars.DataFrame" else "list"
                    annotated = graph["nodes"][binding["node"]]
                    layer = binding["what"]["annotations"]["layer"]
                    data = no_annotations(graph, annotated, layer)
                    args.append(
                        {
                            "kind": "annotations",
                            "name": input["name"],
                            "form": form,
                            "data": data,
                        }
                    )
                elif binding["kind"] == "parameter":
                    parameter = parameters[binding["parameter"]]
                    source = parameter.get("source")
                    limits = (
                        parameter.get("limits", {})
                        if source is None
                        else returned[source]
                    )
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
    finally:
        worker.kill()
        worker.wait()
