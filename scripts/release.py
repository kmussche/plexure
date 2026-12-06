#!/usr/bin/env python3
"""Prepare a release: give the sources its version.

    release.py X.Y.Z    set the version in Cargo.toml and Cargo.lock
    release.py patch    ... the patch version after the last release tag

Run it on a `feat/` branch made from `main` (`just release X.Y.Z`), describe the
revision `chore: release X.Y.Z`, push and open the pull request. When it is merged, tag
the merge with `vX.Y.Z` and push the tag: that publishes the release (`PUBLISH=release`,
see scripts/publish.py). Nothing is bumped afterwards: dev snapshots are numbered from
the last tag (`publish.py version dev`).
"""

import subprocess
import sys

import publish


def main():
    if len(sys.argv) != 2:
        sys.exit(__doc__)
    tag = publish.last_tag()
    cargo = publish.cargo_version()
    wanted = sys.argv[1].removeprefix("v")
    if wanted == "patch":
        wanted = publish.dev_base(cargo, tag)
    new = publish.parse(wanted)
    if new is None:
        sys.exit(f"{wanted!r} is not a version like X.Y.Z")
    released = publish.parse(tag.removeprefix("v")) if tag else None
    if released is not None and new <= released:
        sys.exit(f"{wanted} is not after the last release, {tag}")
    publish.set_cargo_version(cargo, wanted)
    # Cargo.lock has to agree, or nix (--locked) refuses to build.
    subprocess.run(
        ["cargo", "metadata", "--locked", "--offline", "--format-version", "1"],
        check=True,
        stdout=subprocess.DEVNULL,
        cwd=publish.ROOT,
    )
    print(f"version {wanted}; describe the revision `chore: release {wanted}`, then")
    print(f"once merged tag it `v{wanted}` and push the tag")


if __name__ == "__main__":
    main()
