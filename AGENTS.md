# Agent Instructions

This document provides guidelines for AI agents working on this project.

## Tech Stack
- **Language**: Rust
- **Build & Environment**: Nix (Flakes) with [Blueprint](https://github.com/numtide/blueprint) and [Crane](https://github.com/ipetkov/crane).
- **Formatting**: `treefmt` (unified via `nix fmt` and `jj fix`).
- **VCS**: Jujutsu (`jj`).

## Development Workflow
Agents are encouraged to use the following commands for verification:
- `cargo build`: For checking Rust compilation.
- `nix flake check`: To run the full test suite, including clippy and VM integration tests.
- `nix fmt`: To ensure code style consistency.

## Version Control (Jujutsu)
This project uses the Jujutsu VCS. 

- **Commit Messages**: Every time you make a change, you must update the current revision's description to reflect your work using **Conventional Commits** style (e.g., `feat: ...`, `fix: ...`, `chore: ...`). Use the command:
  ```bash
  jj describe -m "type: your commit message"
  ```
- **Constraints**:
  - Do **not** create new revisions (e.g., `jj new`) unless explicitly requested.
  - Do **not** perform any other jujutsu operations that modify the repository state or history, except for updating the description of the working copy, unless explicitly requested.
