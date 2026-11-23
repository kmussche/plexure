{
  inputs,
  pkgs,
  flake,
  system,
}:
let
  craneLib = import ./cranelib.nix {
    inherit inputs pkgs;
  };
  package = flake.packages.${system}.default;
  extraPackages =
    (package.buildInputs or [ ])
    ++ (package.nativeBuildInputs or [ ])
    ++ (package.propagatedBuildInputs or [ ]);
  interactive-check = (
    pkgs.writeShellScriptBin "interactive-check" ''
      nix run .#checks.x86_64-linux.\$1.driverInteractive
    ''
  );
in
craneLib.devShell {
  # Add build dependencies
  packages =
    with pkgs;
    [
      nixd
      cargo-edit
      cargo-release
      interactive-check
      rust-analyzer
      maturin
      python3
      uv
      mcp-nixos
      nixfmt
      taplo
      prettier
    ]
    ++ extraPackages;

  # Add environment variables
  env.PYO3_PYTHON = "${pkgs.python3}/bin/python3";

  # Load custom bash code
  shellHook = ''
    if command -v jj > /dev/null; then
      jj config set --repo fix.tools.treefmt.command '["nix", "fmt", "--", "--stdin", "$path"]'
      jj config set --repo fix.tools.treefmt.patterns '["glob:**/*.rs", "glob:**/*.nix", "glob:**/*.toml", "glob:**/*.json", "glob:**/*.jsonc", "glob:**/*.yaml", "glob:**/*.yml"]'
    fi
  '';
}
