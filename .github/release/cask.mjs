import assert from 'node:assert/strict';

// An Apple Silicon-only cask from before Intel builds is converted on its first publish.
export function updateCask(source, version, digest) {
  if (!/^  arch arm: "ARM64", intel: "X64"$/m.test(source)) {
    assert.match(source, /^  sha256 "[0-9a-f]{64}"$/m, 'Cannot locate Homebrew cask checksum');
    source = source
      .replace(/^(cask "serein" do\n)/m, '$1  arch arm: "ARM64", intel: "X64"\n\n')
      .replace(/^  sha256 "[0-9a-f]{64}"$/m, `  sha256 arm:   "${'0'.repeat(64)}",\n         intel: "${'0'.repeat(64)}"`)
      .replace('-macOS-ARM64.zip"', '-macOS-#{arch}.zip"')
      .replace(/^  depends_on arch: :arm64\n/m, '');
  }
  assert.match(source, /^  version "[^"]+"$/m, 'Cannot locate Homebrew cask version');
  assert.match(source, /^  sha256 arm: +"[0-9a-f]{64}",$/m, 'Cannot locate Homebrew cask arm checksum');
  assert.match(source, /^ +intel: +"[0-9a-f]{64}"$/m, 'Cannot locate Homebrew cask intel checksum');
  assert.match(source, /-macOS-#\{arch\}\.zip"$/m, 'Homebrew cask URL must follow the architecture');
  assert.doesNotMatch(source, /depends_on arch:/, 'Homebrew cask must not pin one architecture');
  return source
    .replace(/(^  version ")[^"]+("$)/m, `$1${version}$2`)
    .replace(/(^  sha256 arm: +")[^"]+(",$)/m, `$1${digest('ARM64')}$2`)
    .replace(/(^ +intel: +")[^"]+("$)/m, `$1${digest('X64')}$2`);
}
