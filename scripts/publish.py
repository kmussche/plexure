#!/usr/bin/env python3
"""Publishes plexure to the PyPI registry of Forgejo Packages (used by CI).

    publish.py version dev     give the sources the version of a dev snapshot
    publish.py version TAG     check that the sources have the version of a release tag
    publish.py upload DIR...   upload what is in the directories, then remove old
                               dev snapshots (releases are always kept)

`upload` needs $FORGEJO_URL, $FORGEJO_OWNER, $FORGEJO_TOKEN (with the
`write:package` scope) and twine.
"""

import json
import os
import re
import subprocess
import sys
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PACKAGES = ("plexure-pyodide", "plexure")
KEEP_DEV = 5
DEV = re.compile(r"(\d+)\.(\d+)\.(\d+)\.dev(\d+)")


def cargo_version():
    manifest = tomllib.loads((ROOT / "Cargo.toml").read_text())
    return manifest["workspace"]["package"]["version"]


def replace(file, pattern, replacement, count):
    path = ROOT / file
    text, found = re.subn(pattern, replacement, path.read_text(), flags=re.MULTILINE)
    if found != count:
        sys.exit(f"{file}: expected {count} matches of {pattern!r}, found {found}")
    path.write_text(text)


def set_dev_version():
    """`X.Y.Z-dev.N` (`X.Y.Z.devN` for Python), N being the number of commits."""
    base = cargo_version()
    if not re.fullmatch(r"\d+\.\d+\.\d+", base):
        sys.exit(f"Cargo.toml has to have the version of the next release, not {base}")
    git = ["git", "-C", str(ROOT)]
    shallow = subprocess.check_output([*git, "rev-parse", "--is-shallow-repository"])
    if shallow.strip() != b"false":
        sys.exit("counting commits needs the whole history, this clone is shallow")
    number = int(subprocess.check_output([*git, "rev-list", "--count", "HEAD"]))
    version = f"{base}-dev.{number}"

    old = re.escape(base)
    replace("Cargo.toml", rf'^version = "{old}"$', f'version = "{version}"', 1)
    # The crates of the workspace, which nix builds with `--locked`.
    members = len(list((ROOT / "crates").glob("*/Cargo.toml")))
    replace(
        "Cargo.lock",
        rf'^(name = "plexure-[a-z]+"\nversion = )"{old}"$',
        rf'\g<1>"{version}"',
        members,
    )
    replace(
        "pyproject.toml",
        rf'"plexure-pyodide=={old}"',
        f'"plexure-pyodide=={base}.dev{number}"',
        1,
    )
    print(version)


def check_release_version(tag):
    version = cargo_version()
    if tag != f"v{version}":
        sys.exit(f"the tag is {tag}, but Cargo.toml has version {version}")
    print(version)


def api(method, path):
    request = urllib.request.Request(
        f"{os.environ['FORGEJO_URL']}/api/v1/packages/{os.environ['FORGEJO_OWNER']}{path}",
        method=method,
        headers={"Authorization": f"token {os.environ['FORGEJO_TOKEN']}"},
    )
    with urllib.request.urlopen(request) as response:
        body = response.read()
    return json.loads(body) if body else None


def project(filename):
    """The name and version of a wheel or sdist."""
    name, version = filename.removesuffix(".tar.gz").split("-")[:2]
    return name.replace("_", "-"), version


def uploaded(name, version):
    try:
        files = api("GET", f"/pypi/{name}/{version}/files")
    except urllib.error.HTTPError as error:
        if error.code == 404:
            return set()
        raise
    return {file["name"] for file in files}  # pyright: ignore[reportOptionalIterable]


def versions(name):
    found, page = [], 1
    while True:
        query = urllib.parse.urlencode(
            {"type": "pypi", "q": name, "page": page, "limit": 50}
        )
        batch = api("GET", f"?{query}")
        if not batch:
            return found
        # `q` matches parts of names.
        found += [package["version"] for package in batch if package["name"] == name]
        page += 1


def outdated(all_versions):
    """The dev snapshots beyond the newest `KEEP_DEV`."""
    dev = [version for version in all_versions if DEV.fullmatch(version)]
    dev.sort(key=lambda v: tuple(map(int, DEV.fullmatch(v).groups())), reverse=True)  # pyright: ignore[reportOptionalMemberAccess]
    return dev[KEEP_DEV:]


def upload(directories):
    files = [file for d in directories for file in sorted(Path(d).iterdir())]
    # In the order of PACKAGES, so that what plexure pins is there before it.
    files.sort(key=lambda file: PACKAGES.index(project(file.name)[0]))
    repository = (
        f"{os.environ['FORGEJO_URL']}/api/packages/{os.environ['FORGEJO_OWNER']}/pypi"
    )
    twine_env = os.environ | {
        "TWINE_USERNAME": os.environ["FORGEJO_OWNER"],
        "TWINE_PASSWORD": os.environ["FORGEJO_TOKEN"],
    }
    for file in files:
        # Forgejo refuses a file twice, as when a job is run again.
        if file.name in uploaded(*project(file.name)):
            print(f"{file.name} is there already", flush=True)
            continue
        subprocess.run(
            [
                "twine",
                "upload",
                "--non-interactive",
                "--repository-url",
                repository,
                file,
            ],
            env=twine_env,
            check=True,
        )
    for name in PACKAGES:
        for version in outdated(versions(name)):
            print(f"removing {name} {version}", flush=True)
            api("DELETE", f"/pypi/{name}/{version}")


def main():
    match sys.argv[1:]:
        case ["version", "dev"]:
            set_dev_version()
        case ["version", tag]:
            check_release_version(tag)
        case ["upload", *directories] if directories:
            upload(directories)
        case _:
            sys.exit(__doc__)


if __name__ == "__main__":
    main()
