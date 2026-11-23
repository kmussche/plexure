{ flake, ... }:
{
  pkgs,
  ...
}:
let
  crate = flake.packages.${pkgs.stdenv.hostPlatform.system}.default;
in
{
  config = {
    environment.systemPackages = [ crate ];
  };

}
