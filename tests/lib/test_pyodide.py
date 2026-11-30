"""Getting Pyodide, with made up files in place of its own."""

import hashlib
import json
from pathlib import Path

import pytest

from plexure import _pyodide

NUMPY = "numpy-2.4.6-cp314-cp314-pyemscripten_2026_0_wasm32.whl"


def asm(version):
    return f'API.version="{version}";API.abiVersion="2026_0";'.encode()


LOCK = json.dumps(
    {
        "packages": {
            "numpy": {"file_name": NUMPY, "version": "2.4.6", "depends": []},
            "other": {},
        }
    }
).encode()
FILES = {"pyodide.asm.mjs": asm("314.0.8"), NUMPY: b"numpy", "pyodide-lock.json": LOCK}


def entry(name):
    return {"file": name, "sha256": hashlib.sha256(FILES[name]).hexdigest()}


PINS = {
    "version": "314.0.8",
    "runtime": [entry("pyodide-lock.json"), entry("pyodide.asm.mjs")],
    "packages": [entry(NUMPY) | {"name": "numpy", "version": "2.4.6"}],
}


@pytest.fixture
def dist(tmp_path, monkeypatch):
    """What a wheel has for browsers."""
    dist = tmp_path / "dist"
    dist.mkdir()
    (dist / "pyodide.json").write_text(json.dumps(PINS))
    monkeypatch.setattr(_pyodide, "BUNDLED", dist)
    monkeypatch.setenv("XDG_CACHE_HOME", str(tmp_path / "cache"))
    monkeypatch.delenv("PLEXURE_PYODIDE_URL", raising=False)
    return dist


@pytest.fixture
def downloaded(tmp_path):
    directory = tmp_path / "downloaded"
    directory.mkdir()
    for name, content in FILES.items():
        (directory / name).write_bytes(content)
    return directory


def check_fetched(dist, names=tuple(FILES)):
    found, files = _pyodide.locate()
    assert found == str(dist)
    assert files is not None
    target = _pyodide.cache_dir(PINS)
    assert files == str(target)
    assert sorted(path.name for path in target.iterdir()) == sorted(
        [*names, "installed.json"]
    )
    lock = json.loads((target / "pyodide-lock.json").read_text())
    assert list(lock["packages"]) == ["numpy"]


def test_fetches_from_a_url(dist, downloaded):
    assert _pyodide.locate() == (None, None)
    _pyodide.main(["fetch", "--url", downloaded.as_uri()])
    check_fetched(dist)


def test_takes_downloaded_files(dist, downloaded, capsys):
    _pyodide.main(["fetch", "--from", str(downloaded)])
    check_fetched(dist)
    assert "warning" not in capsys.readouterr().err


@pytest.mark.parametrize("how", ["--from", "--url"])
def test_refuses_other_content(dist, downloaded, how):
    (downloaded / NUMPY).write_bytes(b"tampered")
    source = str(downloaded) if how == "--from" else downloaded.as_uri()
    with pytest.raises(SystemExit, match="has SHA-256"):
        _pyodide.main(["fetch", how, source])
    assert _pyodide.locate() == (None, None)


@pytest.mark.parametrize(
    ("version", "warned"), [("2.5.0", False), ("3.0.0", True), ("2.3.0", True)]
)
def test_takes_other_versions_of_packages(dist, downloaded, capsys, version, warned):
    other = NUMPY.replace("2.4.6", version)
    (downloaded / NUMPY).unlink()
    (downloaded / other).write_bytes(b"other")
    _pyodide.main(["fetch", "--from", str(downloaded)])
    warning = f"warning: numpy {version} instead of 2.4.6\n"
    assert (warning in capsys.readouterr().err) == warned
    names = ["pyodide.asm.mjs", "pyodide-lock.json", other]
    check_fetched(dist, names)
    lock = json.loads((_pyodide.cache_dir(PINS) / "pyodide-lock.json").read_text())
    assert lock["packages"]["numpy"]["file_name"] == other
    assert lock["packages"]["numpy"]["sha256"] == hashlib.sha256(b"other").hexdigest()


@pytest.mark.parametrize(("version", "warned"), [("314.1.0", False), ("315.0.0", True)])
def test_takes_another_pyodide(dist, downloaded, capsys, version, warned):
    (downloaded / "pyodide.asm.mjs").write_bytes(asm(version))
    _pyodide.main(["fetch", "--from", str(downloaded)])
    warning = f"warning: Pyodide {version} instead of 314.0.8\n"
    assert (warning in capsys.readouterr().err) == warned
    check_fetched(dist)


def test_packages_may_be_left_out(dist, downloaded, capsys):
    (downloaded / NUMPY).unlink()
    _pyodide.main(["fetch", "--from", str(downloaded)])
    assert "warning: numpy is missing" in capsys.readouterr().err
    check_files = _pyodide.locate()[1]
    assert check_files is not None
    lock = json.loads((Path(check_files) / "pyodide-lock.json").read_text())
    assert lock["packages"] == {}


def test_the_runtime_may_not_be_left_out(dist, downloaded):
    (downloaded / "pyodide.asm.mjs").unlink()
    with pytest.raises(SystemExit, match="pyodide.asm.mjs"):
        _pyodide.main(["fetch", "--from", str(downloaded)])
    assert _pyodide.locate() == (None, None)


def test_downloads_are_all_or_nothing(dist, downloaded):
    (downloaded / NUMPY).unlink()
    with pytest.raises(SystemExit, match="error"):
        _pyodide.main(["fetch", "--url", downloaded.as_uri()])
    assert _pyodide.locate() == (None, None)


def test_prints_the_links(dist, capsys, monkeypatch):
    _pyodide.main(["fetch", "--show-urls"])
    base = "https://cdn.jsdelivr.net/pyodide/v314.0.8/full"
    assert capsys.readouterr().out.split() == [
        f"{base}/{name}" for name in ("pyodide.asm.mjs", NUMPY, "pyodide-lock.json")
    ]
    monkeypatch.setenv("PLEXURE_PYODIDE_URL", "https://mirror.example/p/")
    _pyodide.main(["fetch", "--show-urls"])
    first = "https://mirror.example/p/pyodide.asm.mjs\n"
    assert capsys.readouterr().out.startswith(first)


def test_says_when_there_is_nothing_to_fetch_for(dist):
    (dist / "pyodide.json").unlink()
    assert _pyodide.locate() == (None, None)
    with pytest.raises(SystemExit, match="only its wheels can"):
        _pyodide.main(["fetch"])
