"""The versions of releases and dev snapshots (scripts/publish.py)."""

import sys
from pathlib import Path

import pytest

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "scripts"))
import publish  # pyright: ignore[reportMissingImports]


@pytest.mark.parametrize(
    ("cargo", "tag", "expected"),
    [
        ("0.1.1", "v0.1.1", "0.1.2"),  # the release is the last one: the next patch
        ("0.1.2", "v0.1.1", "0.1.2"),  # Cargo.toml was set to the coming release
        ("0.2.0", "v0.1.9", "0.2.0"),  # ... the next minor version, say
        ("0.1.0", "v0.1.4", "0.1.5"),  # a stale Cargo.toml does not go back
        ("0.1.2", None, "0.1.2"),  # nothing released yet
    ],
)
def test_dev_base(cargo: str, tag: str | None, expected: str) -> None:
    assert publish.dev_base(cargo, tag) == expected


def test_parse() -> None:
    assert publish.parse("1.20.3") == (1, 20, 3)
    assert publish.parse("1.2.3-dev.4") is None
