"""The core knows no plugin (see docs/plugins.md): the code of `plexure-core`,
`plexure-ui` and the generic Python modules does not name one, and the generic
Python modules do not import `plexure.ext`. Comments and docstrings may.

Run from the root of the repository; exits with 1 and lists the lines if the
boundary is crossed."""

import re
import sys
from pathlib import Path

#: What only a plugin may name, by what it is.
PLUGINS = {
    "gstreamer": re.compile(r"gstreamer|\bGst\b", re.IGNORECASE),
    "imgui": re.compile(r"imgui", re.IGNORECASE),
}
#: Where the core is.
RUST = ["crates/plexure-core/src", "crates/plexure-ui/src"]
PYTHON = "python/plexure"
#: The one generic module which loads plugins, by name.
LOADER = "_plugin.py"


def code_lines(path: Path):
    """The lines of a source file which are not comments or docstrings."""
    in_docstring = False
    for number, line in enumerate(path.read_text().splitlines(), 1):
        text = line.strip()
        if path.suffix == ".py":
            quotes = text.count('"""')
            if in_docstring:
                in_docstring = quotes % 2 == 0
                continue
            if quotes % 2 == 1:
                in_docstring = True
                continue
            if text.startswith("#"):
                continue
        elif text.startswith("//"):
            continue
        yield number, line


def manifests() -> list[str]:
    """What the manifests of the crates say about who depends on whom."""
    problems = []
    for crate in ("plexure-core", "plexure-ui"):
        text = Path(f"crates/{crate}/Cargo.toml").read_text()
        for dependency in ("plexure-ext", "plexure-gstreamer", "plexure-imgui"):
            if dependency in text:
                problems.append(f"crates/{crate}/Cargo.toml depends on {dependency}")
    # The Python module has no UI (Cargo unifies features under `--workspace`, so
    # this is what its own build has: see `cargo tree -p plexure-py`).
    text = Path("crates/plexure-py/Cargo.toml").read_text()
    if "plexure-ui" in text or re.search(r"plexure-ext\s*=.*\bui\b", text):
        problems.append("crates/plexure-py/Cargo.toml takes the UI")
    return problems


def main() -> int:
    problems = manifests()
    files = [p for d in RUST for p in Path(d).rglob("*.rs")]
    files += [p for p in Path(PYTHON).glob("*.py")]
    for path in files:
        for number, line in code_lines(path):
            for plugin, pattern in PLUGINS.items():
                if pattern.search(line):
                    problems.append(
                        f"{path}:{number}: names the plugin {plugin}: {line.strip()}"
                    )
            if (
                path.name != LOADER
                and path.suffix == ".py"
                and re.search(r"plexure\.ext|from \.ext|from plexure import ext", line)
            ):
                problems.append(f"{path}:{number}: imports a plugin: {line.strip()}")
    for problem in problems:
        print(problem)
    return 1 if problems else 0


if __name__ == "__main__":
    sys.exit(main())
