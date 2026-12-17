"""Writes the Python code blocks of the user guide into files, for type checking:
``python scripts/guide-code.py DIRECTORY``. A file is named after the line of the
guide its code starts on, or what its first line says, as ``# signal_tools.py``, so
that later blocks can import it."""

import re
import sys
from pathlib import Path

GUIDE = Path(__file__).parents[1] / "python" / "plexure" / "guide.md"


def main(directory: Path) -> None:
    text = GUIDE.read_text()
    directory.mkdir(parents=True, exist_ok=True)
    for block in re.finditer(r"^```python\n(.*?)^```$", text, re.MULTILINE | re.DOTALL):
        line = text.count("\n", 0, block.start(1)) + 1
        named = re.match(r"# (\w+\.py)\n", block[1])
        name = named[1] if named else f"guide_line_{line}.py"
        (directory / name).write_text(block[1])


if __name__ == "__main__":
    main(Path(sys.argv[1]))
