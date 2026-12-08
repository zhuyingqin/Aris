// Mirror the desktop installers of a published GitHub release to an AtomGit
// (gitcode.com) release, so mainland users get a fast download source. The
// in-app updater keeps using its signed mirror; only the installers people
// download by hand are copied. Run by .github/workflows/sync-atomgit.yml.
//
// Usage:
//   ATOMGIT_TOKEN=<token with project read/write> ATOMGIT_REPO=<owner>/<repo> //     GH_TOKEN=<github token> node .github/scripts/sync-atomgit-release.cjs <vX.Y.Z | latest>
//
// The token is only read from the environment, sent as a Bearer header and
// never printed. Every upload is verified by downloading it back anonymously,
// which also proves visitors can download without an AtomGit login.

const { execFileSync } = require('child_process');
const crypto = require('crypto');
const fs = require('fs');
const https = require('https');
const os = require('os');
const path = require('path');

const SOURCE_REPOSITORY = process.env.GITHUB_REPOSITORY || 'zhuyingqin/Aris';
const ATOMGIT_API = 'https://api.atomgit.com/api/v5';
const API_TIMEOUT_MS = 60 * 1000;
// A transfer fails when no bytes move for this long, however big the file.
const IDLE_TIMEOUT_MS = 2 * 60 * 1000;
const UPLOAD_ATTEMPTS = 4;
const RETRY_DELAYS_MS = [30 * 1000, 60 * 1000, 120 * 1000];

function parseRepo(value) {
  const match = /^([A-Za-z0-9_.-]+)\/([A-Za-z0-9_.-]+)$/.exec(String(value || '').trim());
  if (!match) throw new Error('ATOMGIT_REPO must look like owner/repo');
  return { owner: match[1], repo: match[2] };
}

function normalizeTag(value) {
  const tag = String(value || '').trim();
  if (!/^v\d+\.\d+\.\d+$/.test(tag)) throw new Error(`Release tag must look like v1.2.3, got "${tag}"`);
  return tag;
}

// Must match the installer names release.yml publishes.
function installerNames(tag) {
  const version = tag.slice(1);
  return [`SomniQ.Studio_${version}_x64-setup.exe`, `SomniQ.Studio_${version}_universal.dmg`];
}

// GitHub reports "sha256:<hex>"; anything else means we cannot verify the copy.
function sourceDigest(asset) {
  const match = /^sha256:([0-9a-f]{64})$/.exec(String(asset?.digest || ''));
  if (!match) throw new Error(`GitHub asset ${asset?.name} has no sha256 digest`);
  return match[1];
}

function httpsUrl(value) {
  const url = new URL(value);
  if (url.protocol !== 'https:' || url.username || url.password) {
    throw new Error('Refusing a non-HTTPS or credentialed URL');
  }
  return url;
}

function formatMiB(bytes) {
  return (bytes / 1024 / 1024).toFixed(1);
}

function sleep(ms) {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

// Upload missing or mismatched installers and return their public URLs.
// `source` and `target` are injected so the flow can be tested offline.
async function syncRelease({ tag, markLatest = false, source, target, log = console.log, wait = sleep }) {
  const names = installerNames(tag);
  const assets = await source.assets(tag, names);
  const branch = await target.defaultBranch();
  let release = await target.release(tag);
  if (!release) {
    log(`Creating AtomGit release ${tag} on ${branch}`);
    await target.create({
      tag_name: tag,
      target_commitish: branch,
      name: `SomniQ Studio ${tag}`,
      body: `SomniQ Studio ${tag} 安装包镜像。更新说明见 https://somni.ensuanx.com/changelog`,
      // Only GitHub's latest release may claim AtomGit's single "latest" badge.
      ...(markLatest ? { release_status: 'latest' } : {}),
    });
    release = await target.release(tag);
    if (!release) throw new Error('AtomGit release is not visible after creation');
  }

  const links = [];
  for (const asset of assets) {
    const expected = sourceDigest(asset);
    const existing = (release.assets || []).find((item) => item.name === asset.name);
    if (existing) {
      // A half-finished earlier upload may not download at all; replace it.
      const check = await target.download(existing).catch((error) => {
        log(`Existing ${asset.name} is not downloadable: ${error.message}`);
        return null;
      });
      if (check?.sha256 === expected) {
        log(`Already mirrored ${asset.name} (anonymous download ${formatMiB(check.bytesPerSecond)} MiB/s)`);
        links.push({ name: asset.name, url: existing.browser_download_url });
        continue;
      }
      log(`Replacing mismatched ${asset.name}`);
      await target.remove(tag, existing);
    }

    const file = await source.file(asset);
    let uploaded = null;
    for (let attempt = 1; attempt <= UPLOAD_ATTEMPTS; attempt++) {
      try {
        log(`Uploading ${asset.name} (${formatMiB(asset.size)} MiB, attempt ${attempt}/${UPLOAD_ATTEMPTS})`);
        const seconds = await target.upload(tag, asset.name, file);
        log(`Uploaded ${asset.name} in ${Math.round(seconds)}s`);
        release = await target.release(tag);
        uploaded = (release?.assets || []).find((item) => item.name === asset.name);
        if (!uploaded) throw new Error('Uploaded attachment is not visible yet');
        const check = await target.download(uploaded);
        if (check.sha256 !== expected) throw new Error('AtomGit attachment digest mismatch');
        log(`Verified ${asset.name} via anonymous download at ${formatMiB(check.bytesPerSecond)} MiB/s`);
        break;
      } catch (error) {
        uploaded = null;
        if (attempt === UPLOAD_ATTEMPTS) throw error;
        const delay = RETRY_DELAYS_MS[Math.min(attempt - 1, RETRY_DELAYS_MS.length - 1)];
        log(`Attempt ${attempt} failed: ${error.message}; retrying in ${delay / 1000}s`);
        const partial = (release?.assets || []).find((item) => item.name === asset.name);
        if (partial) await target.remove(tag, partial).catch(() => {});
        await wait(delay);
      }
    }
    links.push({ name: asset.name, url: uploaded.browser_download_url });
  }
  return links;
}

async function request(url, options, timeoutMs, { allow404 = false } = {}) {
  let response;
  try {
    response = await fetch(url, { ...options, redirect: options.redirect || 'error', signal: AbortSignal.timeout(timeoutMs) });
  } catch {
    // Never echo URLs: upload URLs are signed.
    throw new Error(`${options.method || 'GET'} ${url.hostname} failed or timed out`);
  }
  if (allow404 && response.status === 404) return null;
  if (!response.ok) {
    const detail = (await response.text().catch(() => '')).slice(0, 200).replace(/\s+/g, ' ');
    throw new Error(`${options.method || 'GET'} ${url.hostname}${url.pathname.replace(/\/upload_url$/, '')} returned HTTP ${response.status} ${detail}`);
  }
  return response;
}

function atomGitTarget({ owner, repo, token }) {
  const base = `${ATOMGIT_API}/repos/${encodeURIComponent(owner)}/${encodeURIComponent(repo)}`;
  const auth = { Authorization: `Bearer ${token}` };

  async function api(pathname, { method = 'GET', body, query, allow404 = false } = {}) {
    const url = new URL(`${base}${pathname}`);
    if (query) url.search = new URLSearchParams(query).toString();
    const response = await request(url, {
      method,
      headers: { ...auth, 'Content-Type': 'application/json' },
      ...(body ? { body: JSON.stringify(body) } : {}),
    }, API_TIMEOUT_MS, { allow404 });
    if (!response || response.status === 204) return null;
    const text = await response.text();
    return text ? JSON.parse(text) : null;
  }

  const tagPath = (tag) => `/releases/${encodeURIComponent(tag)}`;

  return {
    async defaultBranch() {
      const info = await api('');
      if (!info?.default_branch) {
        throw new Error('AtomGit repository has no default branch; initialise it with a README first');
      }
      return info.default_branch;
    },
    release: (tag) => api(`/releases/tags/${encodeURIComponent(tag)}`, { allow404: true }),
    create: (body) => api('/releases', { method: 'POST', body }),
    remove: (tag, asset) => api(`${tagPath(tag)}/attach_files/${encodeURIComponent(asset.id)}`, { method: 'DELETE' }),
    async upload(tag, name, file) {
      const slot = await api(`${tagPath(tag)}/upload_url`, { query: { file_name: name } });
      return putFile(httpsUrl(slot.url), slot.headers || {}, file, `上传 ${name}`);
    },
    // Deliberately unauthenticated: this is what a site visitor gets.
    async download(asset) {
      const response = await openDownload(httpsUrl(asset.browser_download_url));
      const type = String(response.headers['content-type'] || '');
      if (type.includes('text/html')) {
        response.resume();
        throw new Error(`${asset.name} downloads as an HTML page (login required?)`);
      }
      const total = Number(response.headers['content-length']) || 0;
      const progress = progressReporter(`校验下载 ${asset.name}`, total);
      const hash = crypto.createHash('sha256');
      await new Promise((resolve, reject) => {
        response.setTimeout(IDLE_TIMEOUT_MS, () => response.destroy(new Error('download stalled')));
        response.on('data', (chunk) => {
          hash.update(chunk);
          progress.add(chunk.length);
        });
        response.on('end', resolve);
        response.on('error', (error) => reject(new Error(`Download of ${asset.name} failed: ${error.message}`)));
      });
      const { bytes, seconds } = progress.finish();
      return { sha256: hash.digest('hex'), bytesPerSecond: bytes / seconds };
    },
  };
}

// Prints "label 12.0 / 128.5 MiB (9%) 3.2 MiB/s" in place on a terminal, or
// one line per 10% when the output is redirected to a file.
function progressReporter(label, total, out = process.stdout) {
  const started = Date.now();
  let done = 0;
  let lastRender = 0;
  let lastDecile = -1;
  function render(final) {
    const seconds = Math.max((Date.now() - started) / 1000, 0.001);
    const percent = total ? Math.min(100, Math.floor((done / total) * 100)) : 0;
    const amount = total ? `${formatMiB(done)} / ${formatMiB(total)} MiB (${percent}%)` : `${formatMiB(done)} MiB`;
    const line = `  ${label}: ${amount}  ${formatMiB(done / seconds)} MiB/s`;
    if (out.isTTY) {
      out.write(`\r${line.padEnd(100)}${final ? '\n' : ''}`);
    } else if (final || Math.floor(percent / 10) > lastDecile) {
      lastDecile = Math.floor(percent / 10);
      out.write(`${line}\n`);
    }
  }
  return {
    add(bytes) {
      done += bytes;
      const now = Date.now();
      if (now - lastRender >= 500) {
        lastRender = now;
        render(false);
      }
    },
    finish() {
      render(true);
      return { bytes: done, seconds: Math.max((Date.now() - started) / 1000, 0.001) };
    },
  };
}

// Stream a file with an explicit Content-Length. node:https keeps the process
// alive for the whole transfer (fetch with a file Blob let Node exit mid-upload).
function putFile(url, headers, file, label) {
  const size = fs.statSync(file).size;
  const cleanHeaders = Object.fromEntries(
    Object.entries(headers).filter(([key]) => key.toLowerCase() !== 'content-length'),
  );
  return new Promise((resolve, reject) => {
    const progress = progressReporter(label, size);
    const req = https.request(url, { method: 'PUT', headers: { ...cleanHeaders, 'Content-Length': size } }, (res) => {
      let detail = '';
      res.setEncoding('utf8');
      res.on('data', (text) => { if (detail.length < 200) detail += text; });
      res.on('end', () => {
        const { seconds } = progress.finish();
        if (res.statusCode >= 200 && res.statusCode < 300) resolve(seconds);
        // Only the hostname: the signed URL must not reach logs.
        else reject(new Error(`PUT ${url.hostname} returned HTTP ${res.statusCode} ${detail.replace(/\s+/g, ' ').slice(0, 200)}`));
      });
      res.on('error', (error) => reject(new Error(`PUT ${url.hostname} response failed: ${error.message}`)));
    });
    req.setTimeout(IDLE_TIMEOUT_MS, () => req.destroy(new Error('upload stalled')));
    req.on('error', (error) => reject(new Error(`PUT ${url.hostname} failed: ${error.message}`)));
    const input = fs.createReadStream(file);
    input.on('data', (chunk) => progress.add(chunk.length));
    input.on('error', (error) => req.destroy(error));
    input.pipe(req);
  });
}

function openDownload(url, redirectsLeft = 5) {
  return new Promise((resolve, reject) => {
    const req = https.get(url, (res) => {
      if ([301, 302, 303, 307, 308].includes(res.statusCode) && res.headers.location) {
        res.resume();
        if (redirectsLeft <= 0) return reject(new Error('Too many redirects'));
        try {
          resolve(openDownload(httpsUrl(new URL(res.headers.location, url)), redirectsLeft - 1));
        } catch (error) {
          reject(error);
        }
        return;
      }
      if (res.statusCode !== 200) {
        res.resume();
        return reject(new Error(`GET ${url.hostname} returned HTTP ${res.statusCode}`));
      }
      resolve(res);
    });
    req.setTimeout(IDLE_TIMEOUT_MS, () => req.destroy(new Error('download did not start')));
    req.on('error', (error) => reject(new Error(`GET ${url.hostname} failed: ${error.message}`)));
  });
}

function githubSource(tag, downloadDir) {
  function gh(args) {
    return execFileSync('gh', args, { encoding: 'utf8', stdio: ['ignore', 'pipe', 'inherit'], maxBuffer: 16 * 1024 * 1024 });
  }
  return {
    async assets(tag, names) {
      const release = JSON.parse(gh(['release', 'view', tag, '-R', SOURCE_REPOSITORY, '--json', 'assets,isDraft']));
      if (release.isDraft) throw new Error(`GitHub release ${tag} is still a draft; publish it first`);
      return names.map((name) => {
        const matches = (release.assets || []).filter((asset) => asset.name === name);
        if (matches.length !== 1) throw new Error(`GitHub release ${tag} is missing ${name}`);
        if (matches[0].state && matches[0].state !== 'uploaded') throw new Error(`${name} is still uploading on GitHub`);
        sourceDigest(matches[0]);
        return matches[0];
      });
    },
    async file(asset) {
      const file = path.join(downloadDir, asset.name);
      const expected = sourceDigest(asset);
      if (!fs.existsSync(file) || await sha256File(file) !== expected) {
        console.log(`Downloading ${asset.name} from GitHub (${formatMiB(asset.size)} MiB)`);
        fs.rmSync(file, { force: true });
        execFileSync('gh', ['release', 'download', tag, '-R', SOURCE_REPOSITORY, '-p', asset.name, '-D', downloadDir, '--clobber'], { stdio: 'inherit' });
        if (await sha256File(file) !== expected) throw new Error(`Downloaded ${asset.name} does not match GitHub's sha256`);
      }
      return file;
    },
  };
}

function sha256File(file) {
  return new Promise((resolve, reject) => {
    const hash = crypto.createHash('sha256');
    fs.createReadStream(file).on('data', (chunk) => hash.update(chunk)).on('error', reject)
      .on('end', () => resolve(hash.digest('hex')));
  });
}

async function main() {
  const token = String(process.env.ATOMGIT_TOKEN || '').trim();
  if (!token) throw new Error('Set ATOMGIT_TOKEN (AtomGit token with project read/write access)');
  const { owner, repo } = parseRepo(process.env.ATOMGIT_REPO);
  const requested = String(process.argv[2] || '').trim();
  if (!requested) throw new Error('Pass a release tag such as v1.2.3, or latest');
  const latestTag = normalizeTag(execFileSync('gh', ['release', 'view', '-R', SOURCE_REPOSITORY, '--json', 'tagName', '-q', '.tagName'], { encoding: 'utf8' }));
  const tag = requested === 'latest' ? latestTag : normalizeTag(requested);
  console.log(`Mirroring ${tag} from ${SOURCE_REPOSITORY} to AtomGit ${owner}/${repo}`);
  const downloadDir = path.join(os.tmpdir(), 'somniq-atomgit-release', tag);
  fs.mkdirSync(downloadDir, { recursive: true });

  const links = await syncRelease({
    tag,
    markLatest: tag === latestTag,
    source: githubSource(tag, downloadDir),
    target: atomGitTarget({ owner, repo, token }),
  });
  console.log(`\nAtomGit mirror ready for ${tag}:`);
  for (const link of links) console.log(`  ${link.name}\n    ${link.url}`);
}

if (require.main === module) {
  let finished = false;
  // Node exits quietly when nothing keeps the event loop alive; never let
  // that look like success.
  process.on('beforeExit', () => {
    if (!finished) {
      console.error('\nAtomGit sync stopped before finishing; run it again to resume.');
      process.exit(1);
    }
  });
  main().then(() => { finished = true; }).catch((error) => {
    finished = true;
    console.error(`\nAtomGit sync failed: ${error.message}`);
    process.exit(1);
  });
}

module.exports = { parseRepo, normalizeTag, installerNames, sourceDigest, httpsUrl, syncRelease, progressReporter, putFile, openDownload };
