#!/usr/bin/env python3
"""Writes ``nix/pyodide.json``: the version of Pyodide and the packages of it which
plexure uses, with their hashes. The plexure wheel has it, for
``plexure pyodide fetch``.

Run with a new version to update; the Emscripten of ``nix/emscripten.nix`` has to
be the one of that version too (``PYODIDE_EMSCRIPTEN_VERSION``).
"""

import hashlib
import json
import subprocess
import sys
import tarfile
from pathlib import Path

# What plexure can show or send to the browser; their dependencies are added.
# The files of Pyodide itself, in its core tarball.
RUNTIME = [
    "pyodide.mjs",
    "pyodide.asm.mjs",
    "pyodide.asm.wasm",
    "python_stdlib.zip",
    "pyodide-lock.json",
]
ROOTS = ["matplotlib", "numpy", "pillow", "polars", "pydantic"]


def main() -> None:
    version = sys.argv[1]
    url = (
        "https://github.com/pyodide/pyodide/releases/download/"
        f"{version}/pyodide-core-{version}.tar.bz2"
    )
    path, sha256 = prefetch(url)
    with tarfile.open(path) as archive:
        lock = json.load(archive.extractfile("pyodide/pyodide-lock.json"))  # pyright: ignore[reportArgumentType]
        runtime = [
            {
                "file": name,
                "sha256": hashlib.sha256(
                    archive.extractfile(f"pyodide/{name}").read()  # pyright: ignore[reportOptionalMemberAccess]
                ).hexdigest(),
            }
            for name in RUNTIME
        ]
    packages = {}
    todo = list(ROOTS)
    while todo:
        # As in the lock file: ``pydantic_core`` is ``pydantic-core``.
        name = todo.pop().lower().replace("_", "-")
        if name not in packages:
            packages[name] = lock["packages"][name]
            todo.extend(packages[name]["depends"])
    out = {
        "version": version,
        "core": {"url": url, "sha256": sha256},
        "runtime": runtime,
        "packages": [
            {
                "name": name,
                "version": package["version"],
                "file": package["file_name"],
                "sha256": package["sha256"],
            }
            for name, package in sorted(packages.items())
        ],
    }
    target = Path(__file__).parents[1] / "nix" / "pyodide.json"
    target.write_text(json.dumps(out, indent=2) + "\n")


def prefetch(url: str) -> tuple[str, str]:
    sha256, path = subprocess.check_output(
        ["nix-prefetch-url", "--print-path", url], text=True
    ).split()
    return path, sha256


if __name__ == "__main__":
    main()
