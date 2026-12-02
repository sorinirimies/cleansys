{
  description = "CleanSys: system cleaner for caches, build output and disk hogs (TUI, GUI, web)";

  inputs.nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";

  outputs = { self, nixpkgs }:
    let
      systems = [ "x86_64-linux" "aarch64-linux" "x86_64-darwin" "aarch64-darwin" ];
      forAll = f: nixpkgs.lib.genAttrs systems (system: f nixpkgs.legacyPackages.${system});
      version = (builtins.fromTOML (builtins.readFile ./Cargo.toml)).workspace.package.version;
    in
    {
      packages = forAll (pkgs: rec {
        cleansys = pkgs.callPackage ./packaging/nix/package.nix {
          src = self;
          inherit version;
        };
        default = cleansys;
      });

      apps = forAll (pkgs:
        let
          pkg = self.packages.${pkgs.stdenv.hostPlatform.system}.cleansys;
          app = bin: { type = "app"; program = "${pkg}/bin/${bin}"; };
        in
        {
          default = app "cleansys";
          cleansys = app "cleansys";
          cleansys-gui = app "cleansys-gui";
          cleansys-web = app "cleansys-web";
        });
    };
}
