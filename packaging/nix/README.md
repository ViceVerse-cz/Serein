# Nix package

The flake exposes `serein` (also the default package) and a development shell for
`x86_64-linux` and `aarch64-darwin` (Nixpkgs 26.11 dropped `x86_64-darwin`). Build on the matching host:

```sh
nix build .#serein
nix run .#serein
nix develop        # cargo, rustc and the native build inputs
```

Linux installs `result/bin/serein`, a `cz.viceverse.serein.desktop` entry and icons.
macOS installs `result/Applications/Serein.app` with `result/bin/serein` linking to
the bundle executable. Both include the notices, font/asset licenses and the
corresponding MPL-2.0 hpke-rs source under `result/share/doc/serein` (inside the
bundle `Resources` on macOS).

The package version is the Cargo workspace version, as with `cargo build`. Nix
installations are updated through Nix; the in-app updater does not replace store
paths. The macOS bundle is not Developer ID signed or notarized.

The build needs `git` and `rustPlatform.bindgenHook`: the bundled BoringSSL is patched with
`git apply` and its bindings are generated through libclang.

CI builds both systems and compares installed notices and source with the checkout.
A successful build does not establish live Discord, keyring, screen capture or
physical audio compatibility. Linux still needs a graphical session, GPU driver,
Secret Service provider and an XDG desktop portal backend.

## Using the upstream flake

The repository flake builds Serein from source for `x86_64-linux` and `aarch64-darwin` (Nixpkgs dropped Intel macOS):

```sh
nix run github:ViceVerse-cz/Serein#serein
nix profile install github:ViceVerse-cz/Serein#serein
```

Or declaring it in the flake:

Both modules below take `inputs` as an argument, so your flake must pass it through `specialArgs` (NixOS) and `extraSpecialArgs` (Home Manager). Without this, importing the modules fails with a missing `inputs` argument.

`flake.nix`
```nix
{
    inputs = {
        nixpkgs.url = "github:NixOS/nixpkgs/nixos-unstable";
        home-manager = {
            url = "github:nix-community/home-manager";
            inputs.nixpkgs.follows = "nixpkgs";
        };
        serein = {
            url = "github:ViceVerse-cz/Serein";
            inputs.nixpkgs.follows = "nixpkgs";
        };
    };

    outputs = { nixpkgs, home-manager, ... }@inputs: {
        # NixOS
        nixosConfigurations.hostname = nixpkgs.lib.nixosSystem {
            system = "x86_64-linux";
            specialArgs = { inherit inputs; };
            modules = [ ./configuration.nix ];
        };

        # Standalone Home Manager
        homeConfigurations.username = home-manager.lib.homeManagerConfiguration {
            pkgs = nixpkgs.legacyPackages.x86_64-linux;
            extraSpecialArgs = { inherit inputs; };
            modules = [ ./home-manager.nix ];
        };
    };
}
```

If you use Home Manager as a NixOS module instead, pass `inputs` through its own option:

```nix
{
    nixosConfigurations.hostname = nixpkgs.lib.nixosSystem {
        system = "x86_64-linux";
        specialArgs = { inherit inputs; };
        modules = [
            ./configuration.nix
            home-manager.nixosModules.home-manager
            {
                home-manager.extraSpecialArgs = { inherit inputs; };
                home-manager.users.username = import ./home-manager.nix;
            }
        ];
    };
}
```

`configuration.nix`
```nix
{
    inputs,
    pkgs,
    ...
}: {
    environment.systemPackages = [
        inputs.serein.packages.${pkgs.stdenv.hostPlatform.system}.default
    ];
}
```

`home-manager.nix` (replace `username` and the home directory with your own, and keep `home.stateVersion` unchanged on upgrades; drop the three identity settings if you merge this into an existing configuration that already sets them):
```nix
{
    inputs,
    pkgs,
    ...
}: {
    home.username = "username";
    home.homeDirectory = "/home/username";
    home.stateVersion = "25.11";
    home.packages = [
        inputs.serein.packages.${pkgs.stdenv.hostPlatform.system}.default
    ];
}
```
