# List the available recipes.
list:
    @just --list

# Serve the web UI, with the file browser showing the examples. Builds what changed
# with cargo, so run it inside `nix develop`. Arguments go to `plexure web`.
run *args:
    build-web
    build-py
    build-pyodide
    PLEXURE_PYTHON="$PYO3_PYTHON" PYTHONPATH="$PWD/python" PLEXURE_PYODIDE="$PWD/target/pyodide" \
      cargo run --package plexure-cli -- web --root examples {{ args }}

# Build the PDFs of the whitepaper (docs/whitepaper.typ) and the architecture
# report (docs/architecture.typ) into docs/. Not shipped or shown by the tool: they
# are background information. Run it inside `nix develop`.
pdf:
    typst compile docs/whitepaper.typ docs/whitepaper.pdf
    typst compile docs/architecture.typ docs/architecture.pdf

# Give the sources the version of a release: `just release 0.1.3`, or `just release
# patch` for the one after the last tag (scripts/release.py says what comes next).
release version:
    python3 scripts/release.py {{ version }}
