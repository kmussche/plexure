"""What a spare worker imports ahead of time, and whether that still holds.

A spare is a Python process which has the libraries of a file imported before
the file is loaded, so that a reload does not wait for them. It only has a
head start: whenever that could make a difference to what the file does, the
process replaces itself with a fresh one (see ``_worker.main``).
"""

import ast
import contextlib
import importlib
import os
import sys
import sysconfig
import tokenize
import warnings
from pathlib import Path

import plexure

_INSTALLED = ("site-packages", "dist-packages")


def _installed(file: str) -> bool:
    """Whether ``file`` is of an installed package or of the standard library.
    Editable installs are not: they change as the project's own code does."""
    path = Path(file)
    if any(part in _INSTALLED for part in path.parts):
        return True
    return path.is_relative_to(sysconfig.get_paths()["stdlib"])


def _uses_plexure(module: object) -> bool:
    """Whether importing ``module`` may declare or make nodes."""
    marks = (plexure, plexure.node, plexure.library, plexure.Parameter)
    values = list(getattr(module, "__dict__", {}).values())
    return any(value is mark for value in values for mark in marks)


def preloadable() -> list[str]:
    """The installed modules which are imported, in the order they were first
    imported: the order can matter."""
    modules = list(sys.modules.items())
    excluded = set()
    for name, module in modules:
        if _uses_plexure(module):
            parts = name.split(".")
            excluded.update(".".join(parts[: i + 1]) for i in range(len(parts)))
    names = []
    for name, module in modules:
        file = getattr(module, "__file__", None)
        if (
            isinstance(file, str)
            and name not in excluded
            and name.split(".")[0] != "plexure"
            and not name.endswith("__main__")
            and _installed(file)
        ):
            names.append(name)
    return names


def imports(sources: list[str]) -> list[str]:
    """The modules the import statements of the files ``sources`` name, wherever
    in them they are."""
    names: set[str] = set()
    for source in sources:
        try:
            with tokenize.open(source) as file:
                tree = ast.parse(file.read())
        except (OSError, SyntaxError, ValueError):
            continue
        for node in ast.walk(tree):
            if isinstance(node, ast.Import):
                names.update(alias.name for alias in node.names)
            elif isinstance(node, ast.ImportFrom):
                module = "." * node.level + (node.module or "")
                names.update(f"{module}:{alias.name}" for alias in node.names)
    return sorted(names)


def _stamp(file: str) -> tuple[int, int] | None:
    try:
        stat = os.stat(file)
    except OSError:
        return None
    return stat.st_mtime_ns, stat.st_size


class Prepared:
    """What a spare imported, to tell later whether it can still be used."""

    def __init__(self, modules: list[str], sources: list[str], imported: list[str]):
        self.modules = modules
        self.sources = sources
        self.imported = imported
        for name in modules:
            # Failing is for the import of the file to report.
            with warnings.catch_warnings(), contextlib.suppress(BaseException):
                warnings.simplefilter("ignore")
                importlib.import_module(name)
        self.files = {
            file: _stamp(file)
            for module in list(sys.modules.values())
            if isinstance(file := getattr(module, "__file__", None), str)
        }

    def stale(self, script: Path) -> bool:
        """Whether a fresh process might do something else with ``script``."""
        # A module which was upgraded or reinstalled.
        if any(_stamp(file) != stamp for file, stamp in self.files.items()):
            return True
        # An import which is gone: else the file could work only because of
        # what is left of it.
        if set(self.imported) - set(imports(self.sources)):
            return True
        # A file of the project which now has the name of what was imported.
        tops = {name.split(".")[0] for name in self.modules}
        return any(
            (script.parent / f"{top}.py").exists()
            or (script.parent / top / "__init__.py").exists()
            for top in tops
        )
