#!/bin/sh
# Refresh vendor/davey from upstream Snazzah/davey.
#
# Usage: tools/vendor-davey.sh [ref]   (default: upstream HEAD)
#
# Copies the upstream `davey` crate (src, manifest, README, CHANGELOG,
# LICENSE), then applies the one-line manifest patch documented in
# vendor/davey/SEREIN-PATCH.md: drop the `js` feature from the `openmls`
# dependency so native builds do not pull in WebAssembly timers. The
# upstream `tests/` directory is not vendored, matching previous vendoring.
# Afterwards: update SEREIN-PATCH.md provenance, bump the `davey` version
# pin in crates/discord-voice/Cargo.toml, resolve the lockfile, and run
# the discord-voice tests.
set -eu

root=$(CDPATH= cd -- "$(dirname "$0")/.." && pwd)
cd "$root"
ref=${1:-HEAD}

tmp=$(mktemp -d)
trap 'rm -rf "$tmp"' EXIT INT TERM

git clone --quiet https://github.com/Snazzah/davey.git "$tmp/upstream"
git -C "$tmp/upstream" checkout --quiet "$ref"
commit=$(git -C "$tmp/upstream" rev-parse HEAD)
version=$(sed -n 's/^version = "\(.*\)"/\1/p' "$tmp/upstream/davey/Cargo.toml" | head -n 1)

rm -rf vendor/davey
mkdir -p vendor/davey
cp -R "$tmp/upstream/davey/src" vendor/davey/src
cp "$tmp/upstream/davey/Cargo.toml" vendor/davey/Cargo.toml.orig
cp "$tmp/upstream/davey/Cargo.toml" vendor/davey/Cargo.toml
cp "$tmp/upstream/davey/README.md" vendor/davey/README.md
cp "$tmp/upstream/davey/CHANGELOG.md" vendor/davey/CHANGELOG.md
cp "$tmp/upstream/LICENSE" vendor/davey/LICENSE

if ! grep -Fq 'features = ["js"]' vendor/davey/Cargo.toml; then
	echo "vendor-davey: openmls js feature not found in upstream manifest; patch needs manual review" >&2
	exit 1
fi
sed -i.bak 's/openmls = { features = \["js"\], version = "0.8.1" }/openmls = "0.8.1"/' vendor/davey/Cargo.toml
rm -f vendor/davey/Cargo.toml.bak
if grep -Fq 'features = ["js"]' vendor/davey/Cargo.toml; then
	echo "vendor-davey: manifest patch did not apply" >&2
	exit 1
fi

printf 'vendored davey %s from %s\n' "$version" "$commit"
printf 'next: update vendor/davey/SEREIN-PATCH.md, the version pin in crates/discord-voice/Cargo.toml, and the lockfile\n'
