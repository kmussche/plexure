"""Entry point of the `plexure` console script.

The wheel bundles the native `plexure` executable (CLI, native UI and web
server) next to this file; this module just hands over to it.
"""

import os
import sys
from pathlib import Path

BINARY = Path(__file__).parent / "bin" / "plexure"


def main() -> None:
    if not BINARY.is_file():
        sys.exit(
            "plexure: the native executable is not bundled in this installation "
            "(source builds only contain the Python library; install a wheel)."
        )
    os.execv(BINARY, [str(BINARY), *sys.argv[1:]])
