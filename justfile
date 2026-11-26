# List the available recipes.
list:
    @just --list

# Serve the web UI, with the file browser showing the examples.
run:
    nix run . -- web --root examples
