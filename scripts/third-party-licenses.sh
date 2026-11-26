#!/usr/bin/env bash
# Writes the license notices of everything plexure includes to the given file.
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
