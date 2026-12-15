{
  description = "Recado comment server with embedded admin console";

  inputs.nixpkgs.url = "https://channels.nixos.org/nixpkgs-unstable/nixexprs.tar.zst";

  outputs =
    { self, nixpkgs }:
    let
      eachSystem = nixpkgs.lib.genAttrs [
        "x86_64-linux"
        "aarch64-linux"
      ];
    in
    {
      packages = eachSystem (system: {
        recado = nixpkgs.legacyPackages.${system}.callPackage ./nix/package.nix { };
        default = self.packages.${system}.recado;
      });

      nixosModules = {
        recado = import ./nix/module.nix self;
        default = self.nixosModules.recado;
      };

      checks = eachSystem (system: {
        recado = import ./nix/check.nix { inherit self nixpkgs system; };
      });
    };
}
