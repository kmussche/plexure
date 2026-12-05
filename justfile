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

# Build the PDF of the whitepaper (docs/whitepaper.typ) into docs/. Not shipped
# or shown by the tool: it is background information. Run it inside `nix develop`.
pdf:
    typst compile docs/whitepaper.typ docs/whitepaper.pdf
