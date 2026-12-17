"""Code versions of nodes (``plexure/_version.py``): what changes them."""

import json
import os
import subprocess
import sys
import zipfile
from pathlib import Path

import pytest

import plexure

SCRIPT = """
import helper
import json
from plexure import Parameter, bind, node

SCALE = 2
REGISTRY = {}

def register(function):
    REGISTRY[function.__name__] = function
    return function

@register
def plugin(x):
    return x

class Model:
    def predict(self, x):
        return x

def scaled(x):
    return x * SCALE

n = Parameter[int]("n", default=1)

@node()
@bind(x=n)
def plain(x: int) -> int:
    "Its docstring."
    return x + 1

@node()
@bind(x=plain)
def helped(x: int) -> int:
    return scaled(x)

@node()
def modelled() -> int:
    return Model().predict(1)

@node()
def imported() -> int:
    return helper.value()

@node()
def registry() -> int:
    return len(REGISTRY)

@node()
def dynamic() -> str:
    return str(globals().get("SCALE"))
"""

HELPER = """
from inner import FACTOR

def value():
    return FACTOR
"""

NAMES = ["plain", "helped", "modelled", "imported", "registry", "dynamic"]


def versions(directory: Path, script: str, **modules: str) -> dict[str, str]:
    path = directory / "nodebook.py"
    path.write_text(script)
    for name, source in {"helper": HELPER, "inner": "FACTOR = 3\n", **modules}.items():
        (directory / f"{name}.py").write_text(source)
    env = {
        **os.environ,
        "PYTHONPATH": str(Path(plexure.__file__).parents[1]),
        "PYTHONDONTWRITEBYTECODE": "1",
    }
    worker = subprocess.run(
        [sys.executable, "-m", "plexure._worker", str(path)],
        input="",
        capture_output=True,
        text=True,
        env=env,
        check=True,
    )
    loaded = json.loads(worker.stdout.splitlines()[0])
    assert loaded["event"] == "loaded", loaded
    return {node["name"]: node["code"] for node in loaded["graph"]["nodes"]}


@pytest.fixture(scope="module")
def before(tmp_path_factory):
    directory = tmp_path_factory.mktemp("versions")
    return directory, versions(directory, SCRIPT)


def changed(before, script=SCRIPT, **modules) -> set[str]:
    directory, old = before
    new = versions(directory, script, **modules)
    return {name for name in NAMES if new[name] != old[name]}


def edit(old: str, new: str) -> str:
    assert old in SCRIPT
    return SCRIPT.replace(old, new)


def test_comments_docstrings_and_layout_change_nothing(before):
    script = edit('"Its docstring."', '"Another."  # and a comment\n')
    script = script.replace("return x * SCALE", "return (x\n            * SCALE)")
    assert changed(before, script) == set()


@pytest.mark.parametrize(
    ("old", "new", "nodes"),
    [
        ("return x + 1", "return x + 2", {"plain"}),
        ("SCALE = 2", "SCALE = 3", {"helped"}),
        ("return x * SCALE", "return x + SCALE", {"helped"}),
        (
            "def predict(self, x):\n        return x",
            "def predict(self, x):\n        return -x",
            {"modelled"},
        ),
        ("def plugin(x):\n    return x", "def plugin(x):\n    return 0", {"registry"}),
    ],
)
def test_what_a_node_refers_to_is_part_of_it(before, old, new, nodes):
    # What uses `globals()` covers the whole script.
    assert changed(before, edit(old, new)) == nodes | {"dynamic"}


def test_modules_of_the_project_count_as_whole_files(before):
    assert changed(before, helper=HELPER + "\nUNUSED = 1\n") == {"imported", "dynamic"}
    assert changed(before, inner="FACTOR = 4\n") == {"imported", "dynamic"}
    assert changed(before, inner="FACTOR = 3  # the same\n") == set()


def test_a_module_which_is_no_file_on_disk_is_covered(tmp_path):
    # As the standard library in Pyodide, which is in a zip.
    with zipfile.ZipFile(tmp_path / "library.zip", "w") as library:
        library.writestr("zipped.py", "VALUE = 1\n")
    script = """
import pathlib
import sys
from plexure import node

sys.path.append(str(pathlib.Path(__file__).with_name("library.zip")))
import zipped

@node()
def read() -> int:
    return zipped.VALUE
"""
    assert versions(tmp_path, script)["read"]
