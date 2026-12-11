# macOS

Releases are signed and notarized. The Nix build is unsigned; see the [Nix package guide](../nix/README.md).

## Homebrew Cask

```sh
brew tap ViceVerse-cz/serein
brew install --cask serein
```

The cask lives in the small [`homebrew-serein`](https://github.com/ViceVerse-cz/homebrew-serein) tap, so installing does not clone this repository. If you tapped the old URL, run `brew untap ViceVerse-cz/serein` first and tap again.

## Standalone Bundle

Download `serein-<version>-macOS-ARM64.zip` (Apple Silicon) or `serein-<version>-macOS-X64.zip` (Intel) from [Releases](https://github.com/ViceVerse-cz/Serein/releases), unzip, and drag `Serein.app` to your `/Applications` folder.
