# macOS

Releases are signed and notarized. The Nix build is unsigned; see the [Nix package guide](../nix/README.md).

## Homebrew Cask

```sh
brew install --cask viceverse-cz/serein/serein
```

The cask lives in the [`homebrew-serein`](https://github.com/ViceVerse-cz/homebrew-serein) repo. On the latest Homebrew versions, `brew install --cask serein` refuses to load from an untrusted tap until you run `brew trust viceverse-cz/serein` (or `brew trust --cask viceverse-cz/serein/serein`).

## Standalone Bundle

Download `serein-<version>-macOS-ARM64.zip` (Apple Silicon) or `serein-<version>-macOS-X64.zip` (Intel) from [Releases](https://github.com/ViceVerse-cz/Serein/releases), unzip, and drag `Serein.app` to your `/Applications` folder.
