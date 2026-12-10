"""Writes the compute graphs of the examples as JSON, for the tests of the layout
(`crates/plexure-ui/src/layout/fixtures/`, read by `layout/tests.rs`).

Run it in the dev shell, with the built module: `PYTHONPATH=python python3 scripts/layout-fixtures.py`.
"""

import runpy
import sys
from pathlib import Path

import plexure

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "crates/plexure-ui/src/layout/fixtures"
# Examples which need more than the dev shell has (a display, GStreamer, a browser).
SKIPPED = {"browser", "imgui_views", "pipelines"}


def main() -> None:
    OUT.mkdir(parents=True, exist_ok=True)
    for path in sorted((ROOT / "examples").glob("*.py")):
        if path.stem in SKIPPED:
            continue
        plexure.clear_graph()
        sys.path.insert(0, str(path.parent))
        try:
            runpy.run_path(str(path), run_name="__plexure_layout__")
        except Exception as error:  # noqa: BLE001
            print(f"{path.name}: skipped, {error!r}")
            continue
        finally:
            sys.path.pop(0)
        (OUT / f"{path.stem}.json").write_text(plexure.graph_json() + "\n")
        print(path.name)


if __name__ == "__main__":
    main()
