"""Paths, values used before and searching.

A `pathlib.Path` parameter has a file picker. `keep_recent` keeps the values used
to pick them again, and `enable_search` searches those, or the choices.

    plexure web examples/files.py
"""

from pathlib import Path

from plexure import Parameter, bind, node

HERE = Path(__file__).parent

script = Parameter[Path](
    "script",
    extensions=".py",
    default=Path(__file__),
    keep_recent=True,
    enable_search=True,
    description="A Python file to look at.",
)
folder = Parameter[Path]("folder", path_type="directory", default=HERE)
pattern = Parameter[str](
    "pattern", default="def ", keep_recent=10, description="What to look for."
)
suffix = Parameter[str](
    "suffix",
    choices=[".py", ".md", ".toml", ".txt", ".json", ".csv"],
    default=".py",
    enable_search=True,
)


@node()
@bind(path=script, text=pattern)
def matching_lines(path: Path, text: str) -> list[str]:
    """The lines of the script which contain the pattern."""
    return [line for line in path.read_text().splitlines() if text in line]


@node()
@bind(directory=folder, ending=suffix)
def files(directory: Path, ending: str) -> list[str]:
    """The files in the folder with that ending."""
    return sorted(p.name for p in directory.iterdir() if p.name.endswith(ending))


@node()
def newest_first() -> Parameter[str]:
    """A parameter whose choices a node finds: the examples there are."""
    found = sorted(HERE.glob("*.py"), key=lambda p: p.stat().st_mtime, reverse=True)
    return Parameter[str](choices=[p.stem for p in found], enable_search=True)


@node()
@bind(name=newest_first)
def size(name: str = "files") -> int:
    return (HERE / f"{name}.py").stat().st_size


@node()
@bind(directory=folder)
def readme(directory: Path) -> Path:
    """A path as a result, shown as text."""
    return directory / "files.py"
