import subprocess
import sys

import pytest

from plexure import _cli

pytestmark = pytest.mark.skipif(
    not _cli.BINARY.is_file(), reason="native executable not bundled"
)


def run(*args):
    return subprocess.run(
        [sys.executable, "-c", "from plexure._cli import main; main()", *args],
        capture_output=True,
        text=True,
        check=False,
    )


def test_version():
    out = run("--version")
    assert out.returncode == 0
    assert "plexure" in out.stdout


def test_help_lists_subcommands():
    out = run("--help").stdout
    assert "ui" in out and "web" in out
