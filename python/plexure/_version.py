"""Code versions of nodes: a digest of the code a node runs, by which Plexure
tells whether a kept result was computed by the same code.

It covers the node's function with its decorators, what it refers to in the
script (definitions, and the statements which make or may change a value), the
whole files of the project's modules it reaches, and the versions of the
installed packages it reaches. Comments, formatting and docstrings are not part
of it. Where that cannot be told, it covers more: a result computed once too
often is harmless, an old one is not.
"""

import ast
import functools
import hashlib
import importlib.metadata
import inspect
import os
import sys
import tokenize
from collections.abc import Callable, Iterable
from pathlib import Path

from plexure import _spare

# Names whose use means that what code refers to cannot be told from it.
_DYNAMIC = frozenset(
    {"__import__", "eval", "exec", "globals", "importlib", "locals", "vars"}
)
_DEFINITIONS = (ast.FunctionDef, ast.AsyncFunctionDef, ast.ClassDef)
_IMPORTS = (ast.Import, ast.ImportFrom)


def _parse(source: str) -> ast.Module:
    """``source`` without docstrings (and other strings which do nothing)."""
    tree = ast.parse(source)
    for node in ast.walk(tree):
        for field in ("body", "orelse", "finalbody"):
            body = getattr(node, field, None)
            if not isinstance(body, list):
                continue
            kept = [
                statement
                for statement in body
                if not (
                    isinstance(statement, ast.Expr)
                    and isinstance(statement.value, ast.Constant)
                )
            ]
            setattr(node, field, kept or [ast.Pass()])
    return tree


def _used(tree: ast.AST) -> set[str]:
    """The names ``tree`` reads which may be of the module: those which are not
    only local to a function in it."""
    loaded: set[str] = set()
    for node in ast.walk(tree):
        if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Load):
            loaded.add(node.id)
        elif isinstance(node, ast.Global):
            loaded.update(node.names)
    if isinstance(tree, (ast.FunctionDef, ast.AsyncFunctionDef)):
        arguments = tree.args
        local = {
            argument.arg
            for argument in (
                *arguments.posonlyargs,
                *arguments.args,
                *arguments.kwonlyargs,
                arguments.vararg,
                arguments.kwarg,
            )
            if argument is not None
        }
        # Parameters hide what is outside, in the body: not in the decorators
        # and defaults, which are evaluated there.
        outside = [*tree.decorator_list, arguments, tree.returns]
        read_outside = {
            node.id
            for part in outside
            if part is not None
            for node in ast.walk(part)
            if isinstance(node, ast.Name)
        }
        loaded -= local - read_outside
    return loaded


def _bound(statement: ast.stmt) -> set[str]:
    """The names a top-level statement gives a value."""
    if isinstance(statement, _DEFINITIONS):
        return {statement.name}
    if isinstance(statement, _IMPORTS):
        return {alias.asname or alias.name.split(".")[0] for alias in statement.names}
    names = set()
    for node in ast.walk(statement):
        if isinstance(node, ast.Name) and isinstance(node.ctx, ast.Store):
            names.add(node.id)
        elif isinstance(node, _DEFINITIONS):
            names.add(node.name)
        elif isinstance(node, _IMPORTS):
            names.update(_bound(node))
    return names


def _imported(statement: ast.Import | ast.ImportFrom, package: str) -> set[str]:
    """The modules an import statement in a module of ``package`` may import."""
    if isinstance(statement, ast.Import):
        return {alias.name for alias in statement.names}
    module = statement.module or ""
    if statement.level:
        parts = package.split(".")
        parts = parts[: len(parts) - statement.level + 1]
        module = ".".join(part for part in (*parts, module) if part)
    # What is imported from a package may be a module of it.
    return {module} | {f"{module}.{alias.name}" for alias in statement.names}


@functools.cache
def _distributions() -> dict[str, list[str]]:
    return dict(importlib.metadata.packages_distributions())


def _package_version(name: str) -> str:
    """What is installed as the package of module ``name``."""
    top = name.split(".")[0]
    if top in sys.stdlib_module_names:
        return ""
    for distribution in (top, *_distributions().get(top, ())):
        try:
            return importlib.metadata.version(distribution)
        except importlib.metadata.PackageNotFoundError:
            continue
    return str(getattr(sys.modules.get(top), "__version__", ""))


class Versions:
    """The code versions of the nodes of one load of a script."""

    def __init__(self, script: Path, source: bytes):
        self.tree = _parse(source.decode(tokenize_encoding(source)))
        self.statements = self.tree.body
        self.dumps = [ast.dump(statement) for statement in self.statements]
        self.binds = [_bound(statement) for statement in self.statements]
        # What imports name only says what a name is, not what is done to it.
        self.imports = {
            name
            for statement, bound in zip(self.statements, self.binds)
            if isinstance(statement, _IMPORTS)
            for name in bound
        }
        # The names by which Plexure and what it has are known.
        self.plexure = {
            name
            for statement, bound in zip(self.statements, self.binds)
            if isinstance(statement, _IMPORTS)
            and any(
                found.split(".")[0] == "plexure" for found in _imported(statement, "")
            )
            for name in bound
        }
        self.definitions = {
            statement.name: statement
            for statement in self.statements
            if isinstance(statement, _DEFINITIONS)
        }
        self.nodes = {
            name
            for name, statement in self.definitions.items()
            if any(self.plexures(d) for d in statement.decorator_list)
        }
        self.mentions = [self.changes(statement) for statement in self.statements]
        self.modules: dict[str, tuple[str, set[str]]] = {}

    def plexures(self, decorator: ast.expr) -> bool:
        """Whether ``decorator`` is one of Plexure's."""
        target: ast.AST = decorator
        while isinstance(target, (ast.Attribute, ast.Call, ast.Subscript)):
            target = target.func if isinstance(target, ast.Call) else target.value
        return isinstance(target, ast.Name) and target.id in self.plexure

    def changes(self, statement: ast.stmt) -> set[str]:
        """The names whose value ``statement`` may change, besides those it
        binds."""
        if isinstance(statement, _IMPORTS):
            return set()
        if not isinstance(statement, _DEFINITIONS):
            return _used(statement) - self.imports
        # A decorator of the script's own may register what it decorates.
        queue = [
            name
            for decorator in statement.decorator_list
            if not self.plexures(decorator)
            for name in _used(decorator)
        ]
        names: set[str] = set()
        while queue:
            name = queue.pop()
            if name not in names and name not in self.imports:
                names.add(name)
                if name in self.definitions:
                    queue.extend(_used(self.definitions[name]))
        return names

    def refers(self, statement: ast.stmt) -> set[str]:
        """The names ``statement`` depends on."""
        used = _used(statement)
        if not (isinstance(statement, _DEFINITIONS) and statement.name in self.nodes):
            return used
        # Nodes it is bound to are upstream in the graph, which counts them.
        wired = {
            node.id
            for decorator in statement.decorator_list
            for node in ast.walk(decorator)
            if isinstance(node, ast.Name) and node.id in self.nodes
        }
        body = {
            node.id
            for part in statement.body
            for node in ast.walk(part)
            if isinstance(node, ast.Name)
        }
        return used - (wired - body)

    def module(self, name: str) -> tuple[str, set[str]]:
        """What stands for the module ``name`` and the modules it imports."""
        if name not in self.modules:
            module = sys.modules.get(name)
            file = getattr(module, "__file__", None)
            if name.split(".")[0] == "plexure" or module is None:
                self.modules[name] = ("", set())
            elif file is None or _spare._installed(file) or not os.path.isfile(file):
                # Also what is no file on disk, such as the standard library in
                # Pyodide, which is in a zip.
                self.modules[name] = (_package_version(name), set())
            elif not file.endswith(".py"):
                # An extension of the project's.
                self.modules[name] = (
                    hashlib.sha256(Path(file).read_bytes()).hexdigest(),
                    set(),
                )
            else:
                with tokenize.open(file) as source:
                    tree = _parse(source.read())
                package = str(getattr(module, "__package__", "") or "")
                imported = {
                    found
                    for node in ast.walk(tree)
                    if isinstance(node, _IMPORTS)
                    for found in _imported(node, package)
                }
                self.modules[name] = (ast.dump(tree), imported)
        return self.modules[name]

    def reached(self, names: Iterable[str]) -> list[str]:
        """What stands for the modules ``names`` and what they import."""
        seen: set[str] = set()
        queue = list(names)
        while queue:
            name = queue.pop()
            if name in seen or name not in sys.modules:
                continue
            seen.add(name)
            # A module is of its package, which was imported with it.
            if "." in name:
                queue.append(name.rsplit(".", 1)[0])
            queue.extend(self.module(name)[1])
        return [f"{name}={self.module(name)[0]}" for name in sorted(seen)]

    def closure(self, start: Iterable[int]) -> list[str]:
        """What stands for the statements ``start`` and all they depend on."""
        included: set[int] = set()
        names: set[str] = set()
        modules: set[str] = set()
        queue = list(start)
        while queue:
            index = queue.pop()
            if index in included:
                continue
            included.add(index)
            statement = self.statements[index]
            for node in ast.walk(statement):
                if isinstance(node, _IMPORTS):
                    modules.update(_imported(node, ""))
            if isinstance(statement, _IMPORTS):
                continue
            for name in self.refers(statement) - names:
                names.add(name)
                for other, bound in enumerate(self.binds):
                    if name in bound or name in self.mentions[other]:
                        queue.append(other)
        if names & _DYNAMIC:
            return self.everything()
        return [self.dumps[i] for i in sorted(included)] + self.reached(modules)

    def everything(self) -> list[str]:
        modules = {
            found
            for node in ast.walk(self.tree)
            if isinstance(node, _IMPORTS)
            for found in _imported(node, "")
        }
        return self.dumps + self.reached(modules)

    def of(self, function: Callable[..., object]) -> str:
        """The code version of the node which calls ``function``."""
        parts: list[str]
        try:
            unwrapped = inspect.unwrap(function)
            module = unwrapped.__module__
            if module != "__plexure__":
                # Of a library of nodes: its whole file.
                parts = [unwrapped.__qualname__, *self.reached([module])]
            else:
                line = unwrapped.__code__.co_firstlineno
                top = next(
                    index
                    for index, statement in enumerate(self.statements)
                    if _first_line(statement) <= line <= (statement.end_lineno or 0)
                )
                parts = [unwrapped.__qualname__, *self.closure([top])]
        except (AttributeError, StopIteration, OSError, SyntaxError, ValueError):
            # No function of which the code can be found.
            parts = self.everything()
        digest = hashlib.sha256(f"{sys.version_info[:2]}".encode())
        for part in parts:
            digest.update(b"\0")
            digest.update(part.encode("utf-8", "surrogatepass"))
        return digest.hexdigest()[:32]


def _first_line(statement: ast.stmt) -> int:
    decorators = getattr(statement, "decorator_list", None)
    return decorators[0].lineno if decorators else statement.lineno


def tokenize_encoding(source: bytes) -> str:
    """The encoding Python reads ``source`` in."""
    lines = iter(source.splitlines(keepends=True))
    return tokenize.detect_encoding(lambda: next(lines, b""))[0]
