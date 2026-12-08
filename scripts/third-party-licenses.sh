#!/usr/bin/env bash
# Writes the license notices of everything Plexure includes to the given file.
# Needs cargo, cargo-about and jq, and the dependencies to be there already.
set -euo pipefail
out=$1
mkdir -p "$(dirname "$out")"
cargo about generate --workspace --offline --locked --fail --output-file "$out" about.hbs

# The fonts egui bundles whose license its manifest does not name.
fonts=$(cargo metadata --format-version 1 --offline --locked |
  jq -r '.packages[] | select(.name == "epaint_default_fonts") | .manifest_path')
{
  printf '\n%s\n' "--------------------------------------------------------------------------------"
  printf 'The Hack font\n\n'
  cat "$(dirname "$fonts")/fonts/Hack-Regular.txt"
} >>"$out"

# The icon of browser nodes (see the file for what it is made of).
{
  printf '\n%s\n' "--------------------------------------------------------------------------------"
  printf 'The Pyodide logo\n\n'
  printf '%s\n' \
    "Part of the logo of Pyodide (https://github.com/pyodide/pyodide) marks pyodide" \
    "nodes. It is licensed under the Mozilla Public License 2.0," \
    "https://mozilla.org/MPL/2.0/; its source is crates/plexure-ui/assets/pyodide-icon.svg" \
    "in the sources of Plexure."
} >>"$out"
