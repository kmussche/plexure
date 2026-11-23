{ flake, pkgs, ... }:
pkgs.testers.runNixOSTest {
  name = "Text NixOS module";

  nodes = {
    machine =
      { ... }:
      {
        imports = [ flake.nixosModules.default ];
        # Configure test system here or add additional machines
      };
  };

  testScript = ''
    start_all()
  '';
}
