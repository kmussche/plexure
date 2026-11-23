{ inputs, ... }:
{
  imports = [
    inputs.treefmt-nix.flakeModule
  ];

  perSystem =
    { config, ... }:
    {
      formatter = config.treefmt.build.wrapper;

      treefmt = {
        projectRootFile = "flake.nix";
        programs = {
          rustfmt.enable = true;
          nixfmt.enable = true;
          taplo.enable = true;
          prettier = {
            enable = true;
            includes = [
              "*.json"
              "*.jsonc"
              "*.yaml"
              "*.yml"
            ];
          };
        };
      };
    };
}
