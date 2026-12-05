#!/usr/bin/env python3
"""Versions and uploads for the CI (the workflows in `.github/workflows`).

    publish.py version dev     give the sources the version of a dev snapshot
    publish.py version TAG     check that the sources have the version of a release tag
    publish.py upload DIR...   upload what is in the directories to a package registry
                               which speaks the PyPI upload protocol

`upload` needs $REGISTRY_URL (of the upload endpoint), $REGISTRY_USER,
$REGISTRY_TOKEN and twine. Releases on PyPI do not use it. Keeping only the newest
snapshots is for the registry to do.
"""

import os
import re
import subprocess
import sys
import tomllib
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent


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
    print(version)


def check_release_version(tag):
    version = cargo_version()
    if tag != f"v{version}":
        sys.exit(f"the tag is {tag}, but Cargo.toml has version {version}")
    print(version)


def upload(directories):
    files = [str(file) for d in directories for file in sorted(Path(d).iterdir())]
    # Not pypi.org: that takes the releases, through trusted publishing (see release.yml).
    env = os.environ | {
        "TWINE_REPOSITORY_URL": os.environ["REGISTRY_URL"],
        "TWINE_USERNAME": os.environ["REGISTRY_USER"],
        "TWINE_PASSWORD": os.environ["REGISTRY_TOKEN"],
    }
    # A job run again uploads files which are there already.
    subprocess.run(
        ["twine", "upload", "--non-interactive", "--skip-existing", *files],
        env=env,
        check=True,
    )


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
