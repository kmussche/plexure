# 14 The name in text, and the package metadata

## Goal

- In text the name is written **Plexure**: the UI (the name at the top left, window
  titles, the About window, messages), documentation (spec, guide, whitepaper,
  architecture, README, plugin docs), docstrings and comments that use it as a name.
  Code keeps `plexure`: the package, module and command names, paths, identifiers,
  cargo/nix/pypi names, and anything quoted as code (`plexure web`, `import plexure`).
- `pyproject.toml`: the description is the About of the GitHub repository, "Plexure
  turns a Python script into a graph of functions whose inputs are bound to other
  functions or to parameters that the user edits.", and `[project.urls]` links to
  `https://github.com/kmussche/plexure` (Homepage, Source, Issues), so that PyPI shows
  it.

## Decisions

- Only the spelling of the name as a word changes, nothing that a program reads.
  Tests which look for UI text are updated with it.
- `Cargo.toml` descriptions (if any) follow the same text.

## Tests

- Existing tests (kittest labels, Playwright selectors) updated; `cargo test
  --workspace`, pytest, e2e selectors grepped for `plexure` as text.


## Done

As planned. Left lowercase on purpose: the eframe application id in `plexure-cli/src/ui.rs`, program-name prefixes of messages printed by the Python side (`plexure: ...`), the `User-Agent` and `$plexure` / `"plexure"` keys, Cargo/nix/pypi names, IndexedDB name, `XDG` directories. The title at the top left, window titles, About window and messages say Plexure; the pyproject description is the GitHub About and `[project.urls]` links to GitHub.
