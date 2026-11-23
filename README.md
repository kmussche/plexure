# Rust Nix Template

A Nix Flake template for Rust. Uses [Blueprint](https://github.com/numtide/blueprint) and [Crane](https://github.com/ipetkov/crane).

## Usage
- `nix develop`: Enter the development shell.
- `nix build`: Build the project.
- `nix run`: Run the project.
- `nix fmt`: Automatically format all files.
- `jj fix`: Automatically format modified files (when using Jujutsu).
- `nix flake check`: Run all checks (clippy, tests, VM tests).
- `cargo build`: Build using cargo (inside `nix develop`).
- `cargo release`: Prepare a release (inside `nix develop`).

## Project Structure
- `nix/package.nix`: Package definition.
- `nix/devshell.nix`: Development shell config.
- `nix/modules/`: NixOS modules.
- `nix/checks/`: Integration tests.
- `src/`: Rust source code.

## VM Testing
Run the NixOS VM test:
`nix build .#checks.x86_64-linux.vm`

Run interactively:
`interactive-check vm`
