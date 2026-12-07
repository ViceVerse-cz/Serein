{
    description = "Tiny, performant, native Discord client written in Rust (egui/wgpu)";

    inputs = {
        nixpkgs.url = "github:nixos/nixpkgs?ref=nixos-unstable";
        flake-parts = {
            url = "github:hercules-ci/flake-parts";
            inputs.nixpkgs-lib.follows = "nixpkgs";
        };
    };

    outputs = inputs @ {
        self,
        nixpkgs,
        flake-parts,
        ...
    }:
        flake-parts.lib.mkFlake {inherit inputs;} {
            systems = [
                "x86_64-linux"
                "aarch64-darwin"
                "x86_64-darwin"
            ];

            perSystem = {
                config,
                pkgs,
                system,
                ...
            }: {
                # nixpkgs still defaults to Rust 1.99; build with 1.100 to match rust-version.
                packages.serein = pkgs.callPackage ./packaging/nix/package.nix {
                    rustPlatform = pkgs.rustPackages_1_100.rustPlatform;
                };
                packages.default = config.packages.serein;

                devShells.default = pkgs.mkShell {
                    name = "serein-dev";

                    inputsFrom = [config.packages.serein];
                };
            };
        };
}
