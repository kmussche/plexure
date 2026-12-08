# 0014 The name is written Plexure in text

- Status: accepted
- Date: 2026-12-08
- Commit: chore: the name is Plexure in text; package description and links

## Context
The name was written `plexure` in prose, the UI and documents, as in code.

## Decision
In text the name is **Plexure**: the UI (title, windows, About, messages), the
documentation, docstrings and comments using it as a name. Everything a program reads
stays `plexure`: package, module and command names, paths, identifiers, cargo, nix and
PyPI names, the eframe application id, IndexedDB and XDG names, keys, the `User-Agent`,
and the `plexure:` prefix of messages of the Python side. The PyPI description is the
About of the GitHub repository, and `[project.urls]` links there.

## Consequences
New text follows it; tests looking for UI text use the capitalised name.
