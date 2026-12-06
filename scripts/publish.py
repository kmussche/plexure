#!/usr/bin/env python3
"""Versions and uploads for the CI (the workflows in `.forgejo` and `.github`).

    publish.py plan            decide from the environment what this run publishes
                               and give the sources the version for it
    publish.py version dev     give the sources the version of a dev snapshot: the
                               patch version after the last release tag, with the
                               number of commits (releases are made by release.py)
    publish.py version TAG     check that the sources have the version of a release tag
    publish.py upload DIR...   upload what is in the directories to a package registry
                               which speaks the PyPI upload protocol

`plan` reads $PUBLISH, a list of `dev` (every push to main) and `release` (every tag
`vX.Y.Z`), and the ref in $GITHUB_REF. It prints `none`, `dev` or `release` and, where
$GITHUB_OUTPUT is, writes it there as `mode`. Publishing needs $REGISTRY_URL (of the
upload endpoint). `upload` also needs $REGISTRY_USER, $REGISTRY_TOKEN and twine; where
trusted publishing is used (GitHub) the workflow uploads instead. How many dev snapshots
are kept is for the registry to say.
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


def parse(version):
    """`X.Y.Z` as a tuple of numbers, or None."""
    match = re.fullmatch(r"(\d+)\.(\d+)\.(\d+)", version)
    return tuple(map(int, match.groups())) if match else None


def dev_base(cargo, tag):
    """The release a dev snapshot leads to: the patch version after the last release
    (the tag, `vX.Y.Z` or None), unless Cargo.toml was set to something later by hand,
    for the next minor version say. Cargo.toml has the last release otherwise."""
    current = parse(cargo)
    if current is None:
        sys.exit(f"Cargo.toml has to have a version like X.Y.Z, not {cargo}")
    released = parse(tag.removeprefix("v")) if tag else None
    if released is None:
        return cargo
    after = (released[0], released[1], released[2] + 1)
    return ".".join(map(str, max(current, after)))


def last_tag():
    """The nearest release tag in the history, or None."""
    run = subprocess.run(
        [
            "git",
            "-C",
            str(ROOT),
            "describe",
            "--tags",
            "--abbrev=0",
            "--match",
            "v[0-9]*",
        ],
        check=False,
        capture_output=True,
        text=True,
    )
    return run.stdout.strip() if run.returncode == 0 else None


def set_cargo_version(old, new):
    """Give the workspace crates, in Cargo.toml and in Cargo.lock (which nix builds
    with `--locked`), the version `new`."""
    old = re.escape(old)
    replace("Cargo.toml", rf'^version = "{old}"$', f'version = "{new}"', 1)
    members = len(list((ROOT / "crates").glob("*/Cargo.toml")))
    replace(
        "Cargo.lock",
        rf'^(name = "plexure-[a-z]+"\nversion = )"{old}"$',
        rf'\g<1>"{new}"',
        members,
    )


def set_dev_version():
    """`X.Y.Z-dev.N` (`X.Y.Z.devN` for Python), N being the number of commits."""
    cargo = cargo_version()
    base = dev_base(cargo, last_tag())
    git = ["git", "-C", str(ROOT)]
    shallow = subprocess.check_output([*git, "rev-parse", "--is-shallow-repository"])
    if shallow.strip() != b"false":
        sys.exit("counting commits needs the whole history, this clone is shallow")
    number = int(subprocess.check_output([*git, "rev-list", "--count", "HEAD"]))
    version = f"{base}-dev.{number}"

    set_cargo_version(cargo, version)
    print(version)


def check_release_version(tag):
    version = cargo_version()
    if tag != f"v{version}":
        sys.exit(f"the tag is {tag}, but Cargo.toml has version {version}")
    print(version)


def plan():
    wanted = os.environ.get("PUBLISH", "").replace(",", " ").split()
    unknown = sorted(set(wanted) - {"dev", "release"})
    if unknown:
        sys.exit(f"PUBLISH has `dev` and `release`, not {', '.join(unknown)}")
    ref = os.environ.get("GITHUB_REF", "")
    mode = "none"
    if ref.startswith("refs/tags/v") and "release" in wanted:
        mode = "release"
    elif ref == "refs/heads/main" and "dev" in wanted:
        mode = "dev"
    if mode != "none" and not os.environ.get("REGISTRY_URL"):
        sys.exit(f"{ref} is to be published ({mode}), but REGISTRY_URL is not set")
    # The tag is not a branch: a tag which is not the version is wrong whatever else.
    if mode == "release":
        check_release_version(os.environ["GITHUB_REF_NAME"])
    elif mode == "dev":
        set_dev_version()
    print(f"mode={mode}")
    if output := os.environ.get("GITHUB_OUTPUT"):
        with open(output, "a") as f:
            f.write(f"mode={mode}\n")


def upload(directories):
    files = [str(file) for d in directories for file in sorted(Path(d).iterdir())]
    env = os.environ | {
        "TWINE_REPOSITORY_URL": os.environ["REGISTRY_URL"],
        "TWINE_USERNAME": os.environ["REGISTRY_USER"],
        "TWINE_PASSWORD": os.environ["REGISTRY_TOKEN"],
    }
    # A job run again uploads files which are there already. Not --skip-existing,
    # which not every registry supports (Forgejo's does not): one file at a time, and
    # a refusal because the file is there is not a failure.
    failed = []
    for file in files:
        run = subprocess.run(
            ["twine", "upload", "--non-interactive", file],
            env=env,
            check=False,
            text=True,
            stdout=subprocess.PIPE,
            stderr=subprocess.STDOUT,
        )
        print(run.stdout, end="")
        if run.returncode == 0:
            continue
        if re.search(r"409|already exists|conflict", run.stdout, re.IGNORECASE):
            print(f"{file} is there already, left as it is")
        else:
            failed.append(file)
    if failed:
        sys.exit(f"not uploaded: {', '.join(failed)}")


def main():
    match sys.argv[1:]:
        case ["plan"]:
            plan()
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
