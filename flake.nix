{
  description = "blip - Declarative self-hosted RSS/Atom media release watchlist reader";

  inputs = {
    nixpkgs.url = "github:NixOS/nixpkgs/nixpkgs-unstable";
  };

  outputs =
    { self, nixpkgs }:
    let
      inherit (nixpkgs) lib;

      systems = [
        "x86_64-linux"
        "aarch64-linux"
        "aarch64-darwin"
        "x86_64-darwin"
      ];

      pkgsFor = lib.genAttrs systems (system: import nixpkgs { inherit system; });
      forAllSystems = f: lib.genAttrs systems (system: f pkgsFor.${system});
    in
    {
      formatter = forAllSystems (pkgs: pkgs.nixfmt-tree);

      devShells = forAllSystems (pkgs: {
        default = pkgs.mkShell {
          packages = with pkgs; [
            # Rust toolchain & IDE tooling
            cargo
            rustc
            clippy
            rustfmt
            rust-analyzer
            cargo-watch

            # Build & local inspection utilities
            cmake
            pkg-config
            sqlite
            postgresql_17
            kubernetes-helm
            nixfmt
          ];

          RUST_SRC_PATH = "${pkgs.rustPlatform.rustLibSrc}";
        };
      });

      checks = lib.genAttrs systems (
        system: lib.mapAttrs' (name: drv: lib.nameValuePair "devshell-${name}" drv) self.devShells.${system}
      );
    };
}
