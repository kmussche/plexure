"""Getting Pyodide, which Plexure does not distribute, for browser nodes.

The Plexure wheel has, in ``pyodide_dist``, Plexure built for Pyodide and
``pyodide.json``, which pins the files of Pyodide by their hashes. They are downloaded from upstream, or taken
from a directory the user downloaded them into, and kept in the cache of the user.
What is downloaded has to be what is pinned. What the user supplies may be another
version, with a warning unless it is compatible.

Only the standard library is used, as nix runs this file on its own.
"""

import argparse
import hashlib
import json
import os
import re
import sys
from collections.abc import Callable
from pathlib import Path
from typing import Any

UPSTREAM = "https://cdn.jsdelivr.net/pyodide/v{version}/full/"
LOCK = "pyodide-lock.json"
# Has the version of Pyodide, which the lock file lacks.
VERSIONED = "pyodide.asm.mjs"
# Written last: the names of the files which are there.
INSTALLED = "installed.json"
# What wheels have of the distribution; source trees do not.
BUNDLED = Path(__file__).parent / "pyodide_dist"


def load_pins(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text())


def pinned(pins: dict[str, Any]) -> dict[str, str]:
    """The SHA-256 of every file of Pyodide, by name; the lock file last."""
    files = {f["file"]: f["sha256"] for f in pins["runtime"] + pins["packages"]}
    files[LOCK] = files.pop(LOCK)
    return files


def cache_dir(pins: dict[str, Any]) -> Path:
    """Where the files for these pins are kept."""
    base = os.environ.get("XDG_CACHE_HOME") or Path.home() / ".cache"
    digest = hashlib.sha256(json.dumps(pins, sort_keys=True).encode()).hexdigest()
    return Path(base) / "plexure" / "pyodide" / f"{pins['version']}-{digest[:12]}"


def complete(directory: Path) -> bool:
    try:
        names = json.loads((directory / INSTALLED).read_text())
    except (OSError, ValueError):
        return False
    return all((directory / name).is_file() for name in names)


def only_pinned(lock: bytes, pins: dict[str, Any]) -> dict[str, Any]:
    """The lock file without the packages which are not there, so that Pyodide does
    not look for them."""
    content = json.loads(lock)
    names = {package["name"] for package in pins["packages"]}
    content["packages"] = {
        name: package for name, package in content["packages"].items() if name in names
    }
    if missing := names - set(content["packages"]):
        raise ValueError(f"{LOCK} lacks {', '.join(sorted(missing))}")
    return content


def install(
    pins: dict[str, Any], read: Callable[[str], bytes], directory: Path
) -> None:
    """Writes the pinned files into ``directory``, each once its hash is right.
    Those already there are not read again, except for the lock file."""
    _begin(directory)
    files = pinned(pins)
    for name, sha256 in files.items():
        target = directory / name
        if name != LOCK and target.is_file() and _hash(target.read_bytes()) == sha256:
            continue
        content = read(name)
        _check(name, content, sha256)
        if name == LOCK:
            content = json.dumps(only_pinned(content, pins)).encode()
        _write(target, content)
    _write(directory / INSTALLED, json.dumps(list(files)).encode())


def install_supplied(pins: dict[str, Any], source: Path, directory: Path) -> list[str]:
    """Writes the files the user put into ``source``, which may be of other versions
    than the pinned ones. Packages may be left out. Returns the warnings about what
    is missing or not compatible.

    A file said to be of the pinned version has to have its content, as it is
    damaged otherwise."""
    warnings = []
    expected = pins["version"]
    contents = {f["file"]: (source / f["file"]).read_bytes() for f in pins["runtime"]}
    found = _runtime_version(contents.get(VERSIONED, b""), "version")
    if found == expected:
        for f in pins["runtime"]:
            _check(f["file"], contents[f["file"]], f["sha256"])
    elif found is None or not compatible(expected, found):
        warnings.append(
            f"Pyodide {found or 'of an unknown version'} instead of {expected}"
        )
    lock = only_pinned(contents[LOCK], pins)
    abi = _runtime_version(contents.get(VERSIONED, b""), "abiVersion")

    for package in pins["packages"]:
        name, pinned_file = package["name"], package["file"]
        path = source / pinned_file
        if not path.is_file():
            other = _other_wheel(source, name, pinned_file)
            if other is None:
                warnings.append(f"{name} is missing: scripts cannot import it")
                del lock["packages"][name]
                continue
            path = other
        content = path.read_bytes()
        entry = lock["packages"][name]
        version = path.name.split("-")[1]
        if path.name == pinned_file:
            # Another Pyodide may have built the same version again.
            rebuilt = found != expected and entry["file_name"] == path.name
            if not (rebuilt and _hash(content) == entry.get("sha256")):
                _check(path.name, content, package["sha256"])
        elif not compatible(package["version"], version):
            warnings.append(f"{name} {version} instead of {package['version']}")
        tag = _platform(path.name)
        if abi and tag != "any" and not tag.endswith(f"_{abi}_wasm32"):
            warnings.append(f"{path.name} is not built for the ABI {abi} of Pyodide")
        entry.update(file_name=path.name, version=version, sha256=_hash(content))
        contents[path.name] = content

    for name, entry in lock["packages"].items():
        # ``pydantic_core`` is ``pydantic-core``.
        needed = {_normalized(n) for n in entry.get("depends", ())}
        if missing := sorted(needed - {_normalized(n) for n in lock["packages"]}):
            warnings.append(f"{name} needs {', '.join(missing)}, which is not there")

    contents[LOCK] = json.dumps(lock).encode()
    _begin(directory)
    for name, content in contents.items():
        _write(directory / name, content)
    _write(directory / INSTALLED, json.dumps(list(contents)).encode())
    return warnings


def compatible(expected: str, found: str) -> bool:
    """Whether ``found`` is compatible with ``expected`` as semantic versions have
    it: not older, and the same up to the first number which is not zero."""

    def numbers(version: str) -> list[int]:
        release = re.match(r"\d+(\.\d+)*", version)
        parts = [int(n) for n in release[0].split(".")] if release else []
        return parts + [0] * (4 - len(parts))

    old, new = numbers(expected), numbers(found)
    significant = next((i + 1 for i, n in enumerate(old) if n), len(old))
    return new >= old and new[:significant] == old[:significant]


def _runtime_version(script: bytes, key: str) -> str | None:
    match = re.search(rb'API\.%s="([^"]+)"' % key.encode(), script)
    return match[1].decode() if match else None


def _platform(wheel: str) -> str:
    return wheel.removesuffix(".whl").split("-")[-1]


def _other_wheel(source: Path, name: str, pinned_file: str) -> Path | None:
    """The one wheel of the package ``name`` in ``source``, if there is one."""

    found = [
        path
        for path in source.glob("*.whl")
        if _normalized(path.name.split("-")[0]) == _normalized(name)
    ]
    if len(found) > 1:
        raise ValueError(
            f"{source} has several wheels of {name} (pinned: {pinned_file})"
        )
    return found[0] if found else None


def _normalized(name: str) -> str:
    return re.sub(r"[-_.]+", "-", name).lower()


def _begin(directory: Path) -> None:
    directory.mkdir(parents=True, exist_ok=True)
    (directory / INSTALLED).unlink(missing_ok=True)


def _write(target: Path, content: bytes) -> None:
    # Complete or not there, also when interrupted.
    partial = target.with_name(f".{target.name}.{os.getpid()}")
    partial.write_bytes(content)
    partial.replace(target)


def _check(name: str, content: bytes, sha256: str) -> None:
    if (found := _hash(content)) != sha256:
        raise ValueError(f"{name} has SHA-256 {found}, expected {sha256}")


def _hash(content: bytes) -> str:
    return hashlib.sha256(content).hexdigest()


def _download(url: str) -> bytes:
    # Not at the top: the worker imports this file also in Pyodide.
    import urllib.request

    print(f"downloading {url}", file=sys.stderr, flush=True)
    request = urllib.request.Request(url, headers={"User-Agent": "plexure"})
    with urllib.request.urlopen(request, timeout=60) as response:
        return response.read()


def locate() -> tuple[str | None, str | None]:
    """The directory of what the wheel has for browsers and that of the files of
    Pyodide, if both are there."""
    if not (BUNDLED / "pyodide.json").is_file():
        return None, None
    files = cache_dir(load_pins(BUNDLED / "pyodide.json"))
    if not complete(files):
        return None, None
    return str(BUNDLED), str(files)


def main(argv: list[str] | None = None) -> None:
    parser = argparse.ArgumentParser(prog="plexure pyodide")
    commands = parser.add_subparsers(dest="command", required=True)
    fetch = commands.add_parser("fetch")
    fetch.add_argument("--url")
    how = fetch.add_mutually_exclusive_group()
    how.add_argument("--from", dest="source", type=Path)
    how.add_argument("--show-urls", action="store_true")
    # For nix: the files of a directory into another.
    assemble = commands.add_parser("assemble")
    for name in ("pins", "source", "target"):
        assemble.add_argument(name, type=Path)
    args = parser.parse_args(argv)

    try:
        if args.command == "assemble":
            source: Path = args.source
            install(
                load_pins(args.pins),
                lambda name: (source / name).read_bytes(),
                args.target,
            )
            return
        if not (BUNDLED / "pyodide.json").is_file():
            sys.exit(
                "error: this installation of Plexure ($PLEXURE_PYTHON) cannot run nodes "
                "in the browser; only its wheels can (source builds and the nix "
                "package, which includes Pyodide, have nothing to fetch for)"
            )
        pins = load_pins(BUNDLED / "pyodide.json")
        base = (
            args.url
            or os.environ.get("PLEXURE_PYODIDE_URL")
            or UPSTREAM.format(version=pins["version"])
        ).rstrip("/")
        if args.show_urls:
            for name in pinned(pins):
                print(f"{base}/{name}")
            print(
                "Download these into one directory, then run "
                "`plexure pyodide fetch --from DIRECTORY`.",
                file=sys.stderr,
            )
            return
        target = cache_dir(pins)
        if args.source is None:
            install(pins, lambda name: _download(f"{base}/{name}"), target)
        else:
            for warning in install_supplied(pins, args.source, target):
                print(f"warning: {warning}", file=sys.stderr)
        print(f"Pyodide {pins['version']} is in {target}")
    except (OSError, ValueError) as error:
        sys.exit(f"error: {error}")


if __name__ == "__main__":
    main()
