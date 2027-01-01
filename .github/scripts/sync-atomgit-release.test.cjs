const assert = require('node:assert/strict');
const test = require('node:test');

const { spawnSync } = require('node:child_process');
const path = require('node:path');

const { parseRepo, normalizeTag, installerNames, sourceDigest, httpsUrl, syncRelease, progressReporter } = require('./sync-atomgit-release.cjs');

const EXE_SHA = 'a'.repeat(64);
const DMG_SHA = 'b'.repeat(64);

function sourceFor(tag) {
  const [exe, dmg] = installerNames(tag);
  return {
    files: [],
    async assets(_tag, names) {
      assert.deepEqual(names, [exe, dmg]);
      return [
        { name: exe, size: 131 * 1024 * 1024, digest: `sha256:${EXE_SHA}` },
        { name: dmg, size: 390 * 1024 * 1024, digest: `sha256:${DMG_SHA}` },
      ];
    },
    async file(asset) {
      this.files.push(asset.name);
      return `/tmp/${asset.name}`;
    },
  };
}

function fakeTarget({ release = null, uploadFailures = 0, digests = {} } = {}) {
  const calls = [];
  let state = release;
  let failuresLeft = uploadFailures;
  return {
    calls,
    async defaultBranch() { return 'main'; },
    async release() { return state && structuredClone(state); },
    async create(body) {
      calls.push(['create', body]);
      state = { tag_name: body.tag_name, assets: [] };
    },
    async remove(_tag, asset) {
      calls.push(['remove', asset.name]);
      state.assets = state.assets.filter((item) => item.name !== asset.name);
    },
    async upload(_tag, name) {
      calls.push(['upload', name]);
      if (failuresLeft-- > 0) throw new Error('HTTP 502');
      state.assets = state.assets.filter((item) => item.name !== name);
      state.assets.push({ id: name, name, browser_download_url: `https://atomgit.com/o/r/releases/download/${name}` });
      return 3;
    },
    async download(asset) {
      calls.push(['download', asset.name]);
      const sha = digests[asset.name] ?? (asset.name.endsWith('.exe') ? EXE_SHA : DMG_SHA);
      return { sha256: sha, bytesPerSecond: 8 * 1024 * 1024 };
    },
  };
}

const quiet = { log() {}, wait: async () => {} };

test('validates repo, tag, digest and URL inputs', () => {
  assert.deepEqual(parseRepo(' somniq/SomniQ-Studio '), { owner: 'somniq', repo: 'SomniQ-Studio' });
  assert.throws(() => parseRepo('https://atomgit.com/a/b'), /owner\/repo/);
  assert.throws(() => parseRepo(undefined), /owner\/repo/);
  assert.equal(normalizeTag('v0.4.86'), 'v0.4.86');
  assert.throws(() => normalizeTag('0.4.86'), /v1\.2\.3/);
  assert.deepEqual(installerNames('v0.4.86'), ['SomniQ.Studio_0.4.86_x64-setup.exe', 'SomniQ.Studio_0.4.86_universal.dmg']);
  assert.equal(sourceDigest({ name: 'x', digest: `sha256:${EXE_SHA}` }), EXE_SHA);
  assert.throws(() => sourceDigest({ name: 'x', digest: null }), /no sha256/);
  assert.throws(() => httpsUrl('http://atomgit.com/file'), /non-HTTPS/);
  assert.throws(() => httpsUrl('https://user:pass@atomgit.com/file'), /credentialed/);
});

test('creates the release on the default branch and uploads both installers', async () => {
  const source = sourceFor('v0.4.86');
  const target = fakeTarget();
  const links = await syncRelease({ tag: 'v0.4.86', markLatest: true, source, target, ...quiet });
  const [create] = target.calls.filter(([kind]) => kind === 'create');
  assert.equal(create[1].tag_name, 'v0.4.86');
  assert.equal(create[1].target_commitish, 'main');
  assert.equal(create[1].release_status, 'latest');
  assert.ok(create[1].name && create[1].body, 'AtomGit rejects an empty name or body');
  assert.deepEqual(links.map((link) => link.name), installerNames('v0.4.86'));
  assert.ok(links.every((link) => link.url.startsWith('https://atomgit.com/')));
  assert.equal(target.calls.filter(([kind]) => kind === 'download').length, 2);
});

test('an older release does not take the latest badge', async () => {
  const target = fakeTarget();
  await syncRelease({ tag: 'v0.4.86', source: sourceFor('v0.4.86'), target, ...quiet });
  const [create] = target.calls.filter(([kind]) => kind === 'create');
  assert.equal('release_status' in create[1], false);
});

test('skips installers whose anonymous download already matches', async () => {
  const [exe, dmg] = installerNames('v0.4.86');
  const source = sourceFor('v0.4.86');
  const target = fakeTarget({
    release: { tag_name: 'v0.4.86', assets: [{ id: 1, name: exe, browser_download_url: 'https://atomgit.com/x.exe' }] },
  });
  await syncRelease({ tag: 'v0.4.86', source, target, ...quiet });
  assert.deepEqual(source.files, [dmg], 'the matching EXE is never re-downloaded from GitHub');
  assert.deepEqual(target.calls.filter(([kind]) => kind === 'upload'), [['upload', dmg]]);
  assert.equal(target.calls.some(([kind]) => kind === 'create'), false);
});

test('replaces an attachment whose content differs', async () => {
  const [exe] = installerNames('v0.4.86');
  const target = fakeTarget({
    release: { tag_name: 'v0.4.86', assets: [{ id: 1, name: exe, browser_download_url: 'https://atomgit.com/x.exe' }] },
    digests: {},
  });
  let checks = 0;
  const realDownload = target.download;
  target.download = async (asset) => (asset.name === exe && checks++ === 0
    ? { sha256: 'c'.repeat(64), bytesPerSecond: 1 }
    : realDownload(asset));
  await syncRelease({ tag: 'v0.4.86', source: sourceFor('v0.4.86'), target, ...quiet });
  const kinds = target.calls.map(([kind, name]) => `${kind}:${name}`);
  assert.ok(kinds.indexOf(`remove:${exe}`) < kinds.indexOf(`upload:${exe}`));
});

test('retries a dropped upload and gives up after four attempts', async () => {
  const flaky = fakeTarget({ uploadFailures: 2 });
  await syncRelease({ tag: 'v0.4.86', source: sourceFor('v0.4.86'), target: flaky, ...quiet });
  assert.equal(flaky.calls.filter(([kind]) => kind === 'upload').length, 4, 'two failures, then one upload per installer');

  const broken = fakeTarget({ uploadFailures: 99 });
  await assert.rejects(
    syncRelease({ tag: 'v0.4.86', source: sourceFor('v0.4.86'), target: broken, ...quiet }),
    /HTTP 502/,
  );
  assert.equal(broken.calls.filter(([kind]) => kind === 'upload').length, 4);
});

test('rejects an upload whose downloaded copy does not match GitHub', async () => {
  const [exe] = installerNames('v0.4.86');
  const target = fakeTarget({ digests: { [exe]: 'd'.repeat(64) } });
  await assert.rejects(
    syncRelease({ tag: 'v0.4.86', source: sourceFor('v0.4.86'), target, ...quiet }),
    /digest mismatch/,
  );
});

test('replaces an earlier attachment that no longer downloads', async () => {
  const [exe] = installerNames('v0.4.86');
  const target = fakeTarget({
    release: { tag_name: 'v0.4.86', assets: [{ id: 1, name: exe, browser_download_url: 'https://atomgit.com/x.exe' }] },
  });
  let first = true;
  const realDownload = target.download;
  target.download = async (asset) => {
    if (asset.name === exe && first) {
      first = false;
      throw new Error('GET atomgit.com returned HTTP 404');
    }
    return realDownload(asset);
  };
  const links = await syncRelease({ tag: 'v0.4.86', source: sourceFor('v0.4.86'), target, ...quiet });
  assert.equal(links.length, 2);
  assert.ok(target.calls.some(([kind, name]) => kind === 'remove' && name === exe));
});

test('progress prints one line per 10% when output is not a terminal', () => {
  const lines = [];
  const out = { isTTY: false, write: (text) => lines.push(text) };
  const progress = progressReporter('上传 x.exe', 100 * 1024 * 1024, out);
  for (let i = 0; i < 100; i++) progress.add(1024 * 1024);
  const { bytes } = progress.finish();
  assert.equal(bytes, 100 * 1024 * 1024);
  assert.match(lines.at(-1), /上传 x\.exe: 100\.0 \/ 100\.0 MiB \(100%\)/);
  assert.ok(lines.length >= 2 && lines.length <= 12, `got ${lines.length} lines`);
});

test('the command line reports missing configuration as a failure', () => {
  const script = path.join(__dirname, 'sync-atomgit-release.cjs');
  const result = spawnSync(process.execPath, [script, 'v0.4.86'], {
    env: { ...process.env, ATOMGIT_TOKEN: '', ATOMGIT_REPO: '' },
    encoding: 'utf8',
  });
  assert.equal(result.status, 1);
  assert.match(result.stderr, /Set ATOMGIT_TOKEN/);
});
