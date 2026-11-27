"""The Pyodide distribution which the web UI of plexure computes pyodide nodes with
in the browser. Installed by ``plexure[pyodide]``; there is nothing to call."""

from pathlib import Path

# What ``plexure web`` serves to browsers.
DIST = Path(__file__).parent / "dist"
