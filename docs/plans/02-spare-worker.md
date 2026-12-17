# 02 A spare worker

**Needs plans 01.**

## Goal
A reload does not import numpy, torch and the like again: a spare Python process has
them already and imports the file.

## Decisions
- The spare imports the installed modules the last load had imported, in the order they
  were first imported (the order can matter, as of numpy and Polars). The project's own
  modules, editable installs and modules which use Plexure are never imported ahead.
- A spare which is no longer right replaces itself by a fresh process before importing
  the file: a file of an imported module changed, or an import statement of the project
  is gone (else code could work only because of the leftover).
- A script which sets up something before importing (an environment variable) is not
  detected: `--no-spare` turns the spare off.
- A fork server was turned down: forking with threads or CUDA is unsafe.

## Design
`_worker.py` (`--spare`), `Event::Loaded::preload`, `Source` (command of a spare),
`session.rs` (one spare per session, taken by the next load), `--no-spare` on the
commands which have `--max-runs`.

## Tests
pytest for what is preloaded and when a spare starts afresh; session tests.

## Docs
Specification ("Reloading"), guide, architecture (processes).

## Done
As planned. What libraries log while imported ahead is lost (the specification says so).
