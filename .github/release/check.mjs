// Offline release smoke; never invokes semantic-release publishing or Apple services.
import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import { execFileSync } from 'node:child_process';
import { load } from 'js-yaml';
import { analyzeCommits } from '@semantic-release/commit-analyzer';
import { generateNotes } from '@semantic-release/release-notes-generator';
import getLastRelease from './node_modules/semantic-release/lib/get-last-release.js';
import { updateCask } from './cask.mjs';
import { generateReleaseNotes } from './notes.mjs';

const logger = { log() {} };
for (const [message, expected] of [
  ['fix(ui): fix scrolling', 'patch'], ['feat(ui): add search', 'minor'],
  ['feat!: change storage format', 'major'], ['docs: update guide', null],
]) {
  assert.equal(await analyzeCommits({ preset: 'conventionalcommits' }, {
    cwd: process.cwd(), logger, commits: [{ message, hash: 'abcdef1' }],
  }), expected);
}
assert.equal(getLastRelease({
  branch: { type: 'release', tags: [
    { version: '1.1.0-nightly.20260913.9', gitTag: 'v1.1.0-nightly.20260913.9', channels: [null] },
    { version: '1.0.0', gitTag: 'v1.0.0', channels: [null] },
  ] }, options: { tagFormat: 'v${version}' },
}).version, '1.0.0');
const notes = await generateNotes({ preset: 'conventionalcommits' }, {
  cwd: process.cwd(), logger, options: { repositoryUrl: 'https://github.com/example/serein' },
  commits: [{ message: 'fix(ui): fix scrolling', hash: 'abcdef1' }],
  lastRelease: { gitTag: 'v1.0.0' }, nextRelease: { version: '1.0.1', gitTag: 'v1.0.1' },
});
assert(notes.includes('fix scrolling'));

const releaseNotesContext = {
  cwd: process.cwd(), logger, options: { repositoryUrl: 'https://github.com/ViceVerse-cz/Serein' },
  commits: [
    { hash: 'eb98a663421d6e142fe0f5f3be6f175a1b95a8e9', author: { name: 'Release Note Author', email: 'release-note-author@example.invalid' }, message: 'feat(ui): add category and channel permission settings (#149)' },
    { hash: 'baec1dfc7b5755b0f063a1ea16d05f81936d0dc0', author: { name: 'Audio Note Author', email: 'audio-note-author@example.invalid' }, message: 'feat(audio): bundle notification sounds (#140)' },
  ],
  lastRelease: { gitTag: 'v1.0.0' },
  nextRelease: { version: '1.0.0', gitHead: 'v1.0.0-nightly.10.1' },
};
const prodNotes = await generateReleaseNotes('production', { preset: 'conventionalcommits' }, releaseNotesContext);
assert(prodNotes.includes('category and channel permission settings'));
assert(prodNotes.includes('notification sounds'));
assert(prodNotes.includes('by Release Note Author'));
assert(prodNotes.includes('[#149](https://github.com/ViceVerse-cz/Serein/pull/149)'));
assert(prodNotes.includes('## New Contributors'));
assert(prodNotes.indexOf('## New Contributors') > prodNotes.indexOf('notification sounds'));
assert(prodNotes.includes('Release Note Author made their first contribution'));

const nightlyNotes = await generateReleaseNotes('nightly', { preset: 'conventionalcommits' }, releaseNotesContext);
assert(nightlyNotes.includes('category and channel permission settings'));
assert(!nightlyNotes.includes('notification sounds'));

// The tap's Apple Silicon-only cask becomes a per-architecture cask on its next publish.
const armOnlyCask = `cask "serein" do
  version "1.0.0-nightly.1"
  sha256 "${'a'.repeat(64)}"

  url "https://github.com/ViceVerse-cz/Serein/releases/download/v#{version}/serein-v#{version}-macOS-ARM64.zip"
  name "Serein"

  depends_on arch: :arm64
  depends_on macos: :sonoma

  app "Serein.app"
end
`;
const digest = arch => (arch === 'ARM64' ? 'b' : 'c').repeat(64);
const cask = updateCask(armOnlyCask, '1.0.0-nightly.2', digest);
assert.match(cask, /^  arch arm: "ARM64", intel: "X64"$/m);
assert.match(cask, /^  version "1\.0\.0-nightly\.2"$/m);
assert.match(cask, new RegExp(`^  sha256 arm: +"${'b'.repeat(64)}",\n +intel: +"${'c'.repeat(64)}"$`, 'm'));
assert.match(cask, /serein-v#\{version\}-macOS-#\{arch\}\.zip"$/m);
assert(!cask.includes('depends_on arch') && cask.includes('depends_on macos: :sonoma'));
assert.equal(updateCask(cask, '1.0.0-nightly.2', digest), cask);

const workflow = load(readFileSync('.github/workflows/release.yml', 'utf8'));
assert.deepEqual(Object.keys(workflow.on), ['schedule', 'workflow_dispatch']);
assert(workflow.jobs.build.strategy.matrix.os.includes('windows-11-arm'));
assert(workflow.jobs.build.strategy.matrix.os.includes('macos-latest'));
// GitHub's x64 macOS image; macos-13 was retired and left the job queued with no runner.
assert(workflow.jobs.build.strategy.matrix.os.includes('macos-26-intel'));
const macRuns = workflow.jobs.build.steps
  .filter(step => step.if === "runner.os == 'macOS'")
  .map(step => step.run ?? '').join('\n');
// Shipped updaters resolve serein-<tag>-macOS-<arch>.zip by name, so dropping the
// archive strands every installed Mac on its version with no in-app recovery.
assert(macRuns.includes('$ASSET.zip'), 'Mac builds must keep the .zip auto-update asset');
for (const job of Object.values(workflow.jobs)) {
  for (const step of job.steps ?? []) {
    if (step.run && step.shell !== 'pwsh') execFileSync('bash', ['-n'], { input: step.run });
  }
}
execFileSync('bash', ['-n', 'packaging/macos/sign-release.sh']);
execFileSync('bash', ['packaging/macos/test_sign_release.sh'], { stdio: 'inherit' });
execFileSync(process.env.PYTHON || 'python3', ['-c', `
import glob, os, pathlib, shutil, subprocess, tempfile, tomllib
root = pathlib.Path.cwd()
manifest = tomllib.loads((root / 'Cargo.toml').read_text())
with tempfile.TemporaryDirectory() as directory:
    fixture = pathlib.Path(directory)
    paths = ['Cargo.toml', 'Cargo.lock', 'fuzz/Cargo.lock', 'packaging/macos/Info.plist']
    for member in manifest['workspace']['members']:
        paths.extend(glob.glob(member + '/Cargo.toml'))
    for path in paths:
        (fixture / path).parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(root / path, fixture / path)
    os.chdir(fixture)
    for version in ['1.2.3-nightly.20260913.9', '1.2.3']:
        subprocess.run([os.sys.executable, str(root / '.github/release/version.py'), version], check=True)
        assert tomllib.loads(pathlib.Path('Cargo.toml').read_text())['workspace']['package']['version'] == version
        for lock in ['Cargo.lock', 'fuzz/Cargo.lock']:
            packages = tomllib.loads(pathlib.Path(lock).read_text())['package']
            original = tomllib.loads((root / lock).read_text())['package']
            assert [p for p in packages if 'source' in p] == [p for p in original if 'source' in p]
            assert next(p['version'] for p in packages if p['name'] == 'model' and 'source' not in p) == version
    import plistlib
    assert plistlib.loads(pathlib.Path('packaging/macos/Info.plist').read_bytes())['CFBundleShortVersionString'] == '1.2.3'
`], { stdio: 'inherit' });
console.log('Release smoke passed: semantic bumps/notes, nightly isolation, manifest/lock versions, YAML and shell syntax.');
