// Package only reviewed plugin directories, never working-tree files. Keep
// the ZIP format in sync with SomniQ Site's scripts/sync-plugins.cjs.
'use strict';

const { execFileSync } = require('node:child_process');
const crypto = require('node:crypto');
const fs = require('node:fs');
const path = require('node:path');
const zlib = require('node:zlib');

const MAX_FILES = 2048;
const MAX_BYTES = 32 * 1024 * 1024;
const PACKAGE_NAME = /^(?:@[a-z0-9-~][a-z0-9-._~]*\/)?[a-z0-9-~][a-z0-9-._~]*$/;
const SEMVER = /^\d+\.\d+\.\d+(?:-[0-9A-Za-z.-]+)?(?:\+[0-9A-Za-z.-]+)?$/;
const ARCHIVE_NAME = /^[a-z0-9][a-z0-9._-]*-\d+\.\d+\.\d+[0-9A-Za-z.+-]*\.zip$/;

function git(repo, args, encoding = 'utf8') {
  return execFileSync('git', ['-C', repo, ...args], {
    encoding,
    maxBuffer: 2 * MAX_BYTES,
    stdio: ['ignore', 'pipe', 'pipe'],
  });
}

function listTree(repo, commit, directory) {
  const output = git(repo, ['ls-tree', '-r', '-z', '--full-tree', commit, '--', `${directory}/`]);
  return output.split('\0').filter(Boolean).map(line => {
    const tab = line.indexOf('\t');
    const [mode, type, hash] = line.slice(0, tab).split(' ');
    const file = line.slice(tab + 1);
    if (!file.startsWith(`${directory}/`)) throw new Error(`Unexpected tree entry outside ${directory}: ${file}`);
    return { mode, type, hash, path: file.slice(directory.length + 1) };
  });
}

/** The desktop drops Python bytecode when it reads a package. */
function isBytecode(file) {
  return file.split('/').includes('__pycache__') || /\.py[co]$/.test(file);
}

function checkPath(file) {
  const parts = file.split('/');
  if (!file || file.startsWith('/') || file.includes('\\') || file.includes(':') || file.includes('\0')
      || parts.some(part => part === '' || part === '.' || part === '..')) {
    throw new Error(`Unsafe package path: ${file}`);
  }
}

/**
 * Applies the desktop's package rules to Git tree entries: regular files only,
 * no unsafe or case-colliding paths, at most 2048 files and 32 MiB.
 */
function collectFiles(entries, readBlob) {
  const files = [];
  const folded = new Map();
  const executable = [];
  let total = 0;
  for (const entry of entries) {
    if (isBytecode(entry.path)) continue;
    checkPath(entry.path);
    if (entry.type !== 'blob' || !['100644', '100755'].includes(entry.mode)) {
      throw new Error(`Only regular files are allowed in a package: ${entry.path} (${entry.mode})`);
    }
    const key = entry.path.toLowerCase();
    if (folded.has(key)) throw new Error(`Paths differ only by case: ${folded.get(key)} and ${entry.path}`);
    folded.set(key, entry.path);
    if (entry.mode === '100755') executable.push(entry.path);
    const bytes = readBlob(entry.hash);
    total += bytes.length;
    if (files.length + 1 > MAX_FILES) throw new Error(`A package may contain at most ${MAX_FILES} files`);
    if (total > MAX_BYTES) throw new Error('A package may contain at most 32 MiB');
    files.push({ path: entry.path, bytes });
  }
  files.sort((a, b) => Buffer.compare(Buffer.from(a.path), Buffer.from(b.path)));
  return { files, executable, bytes: total };
}

// --- Deterministic ZIP writer (deflate, no ZIP64; packages are at most 32 MiB). ---

const CRC_TABLE = Array.from({ length: 256 }, (_, n) => {
  let c = n;
  for (let k = 0; k < 8; k += 1) c = c & 1 ? 0xedb88320 ^ (c >>> 1) : c >>> 1;
  return c >>> 0;
});

function crc32(bytes) {
  let crc = 0xffffffff;
  for (const byte of bytes) crc = CRC_TABLE[(crc ^ byte) & 0xff] ^ (crc >>> 8);
  return (crc ^ 0xffffffff) >>> 0;
}

function dosTime(isoDate) {
  const date = new Date(isoDate);
  if (Number.isNaN(date.getTime())) throw new Error(`Invalid archive date: ${isoDate}`);
  const year = Math.min(Math.max(date.getUTCFullYear(), 1980), 2107);
  return {
    time: (date.getUTCHours() << 11) | (date.getUTCMinutes() << 5) | Math.floor(date.getUTCSeconds() / 2),
    date: ((year - 1980) << 9) | ((date.getUTCMonth() + 1) << 5) | date.getUTCDate(),
  };
}

/**
 * Package files sit at the archive root, so extracting `name-version.zip`
 * gives a `name-version` folder that directly contains package.json — the
 * folder the desktop's "Import local package" asks for.
 */
function createZip(files, isoDate) {
  const { time, date } = dosTime(isoDate);
  const directories = new Set();
  for (const file of files) {
    const parts = file.path.split('/');
    for (let index = 1; index < parts.length; index += 1) directories.add(`${parts.slice(0, index).join('/')}/`);
  }
  const entries = [
    ...[...directories].map(name => ({ path: name, bytes: Buffer.alloc(0), directory: true })),
    ...files.map(file => ({ ...file, directory: false })),
  ].sort((a, b) => Buffer.compare(Buffer.from(a.path), Buffer.from(b.path)));

  const chunks = [];
  const central = [];
  let offset = 0;
  for (const entry of entries) {
    const name = Buffer.from(entry.path, 'utf8');
    const deflated = entry.directory ? entry.bytes : zlib.deflateRawSync(entry.bytes, { level: 9 });
    const stored = entry.directory || deflated.length >= entry.bytes.length;
    const data = stored ? entry.bytes : deflated;
    const crc = crc32(entry.bytes);

    const local = Buffer.alloc(30);
    local.writeUInt32LE(0x04034b50, 0);
    local.writeUInt16LE(20, 4);
    local.writeUInt16LE(0x0800, 6); // UTF-8 names
    local.writeUInt16LE(stored ? 0 : 8, 8);
    local.writeUInt16LE(time, 10);
    local.writeUInt16LE(date, 12);
    local.writeUInt32LE(crc, 14);
    local.writeUInt32LE(data.length, 18);
    local.writeUInt32LE(entry.bytes.length, 22);
    local.writeUInt16LE(name.length, 26);
    local.writeUInt16LE(0, 28);
    chunks.push(local, name, data);

    const header = Buffer.alloc(46);
    header.writeUInt32LE(0x02014b50, 0);
    header.writeUInt16LE(0x0314, 4); // made by Unix, spec 2.0: mode bits below
    header.writeUInt16LE(20, 6);
    header.writeUInt16LE(0x0800, 8);
    header.writeUInt16LE(stored ? 0 : 8, 10);
    header.writeUInt16LE(time, 12);
    header.writeUInt16LE(date, 14);
    header.writeUInt32LE(crc, 16);
    header.writeUInt32LE(data.length, 20);
    header.writeUInt32LE(entry.bytes.length, 24);
    header.writeUInt16LE(name.length, 28);
    header.writeUInt32LE(entry.directory ? ((0o40755 << 16) | 0x10) >>> 0 : (0o100644 << 16) >>> 0, 38);
    header.writeUInt32LE(offset, 42);
    central.push(header, name);
    offset += local.length + name.length + data.length;
  }
  const centralSize = central.reduce((sum, chunk) => sum + chunk.length, 0);
  const end = Buffer.alloc(22);
  end.writeUInt32LE(0x06054b50, 0);
  end.writeUInt16LE(entries.length, 8);
  end.writeUInt16LE(entries.length, 10);
  end.writeUInt32LE(centralSize, 12);
  end.writeUInt32LE(offset, 16);
  return Buffer.concat([...chunks, ...central, end]);
}


const repo = path.resolve(__dirname, '../..');
const output = path.join(repo, 'dist', 'plugins');
const release = git(repo, ['rev-parse', '--verify', 'HEAD^{commit}']).trim();
const isoDate = git(repo, ['log', '-1', '--format=%cI', release]).trim();
const sources = JSON.parse(git(repo, ['show', `${release}:examples/plugins/official.json`]));
const sums = [];
fs.mkdirSync(output, { recursive: true });
for (const dir of sources) {
  checkPath(dir);
  if (!dir.startsWith('examples/plugins/')) throw new Error('Unexpected plugin root');
  const { files } = collectFiles(listTree(repo, release, dir), hash => git(repo, ['cat-file', 'blob', hash], 'buffer'));
  const { name, version } = JSON.parse(files.find(file => file.path === 'package.json').bytes);
  const slug = name.split('/').pop();
  const archive = `${slug}-${version}.zip`;
  if (!PACKAGE_NAME.test(name) || !SEMVER.test(version) || !ARCHIVE_NAME.test(archive) || path.basename(dir) !== slug) {
    throw new Error(`Invalid release package: ${dir}`);
  }
  if (slug === 'journal-advisor' && files.map(file => file.path).join(',') !== 'package.json,ui.json') {
    throw new Error('Journal Advisor must contain only the two web panel manifests');
  }
  const bytes = createZip(files, isoDate);
  fs.writeFileSync(path.join(output, archive), bytes, { flag: 'wx' });
  sums.push(`${crypto.createHash('sha256').update(bytes).digest('hex')}  ${archive}`);
}
fs.writeFileSync(path.join(output, 'plugins.sha256'), sums.join('\n') + '\n');
console.log(`Packaged ${sums.length} plugins from ${release}`);
