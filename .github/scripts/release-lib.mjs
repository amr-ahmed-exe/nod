import { createHash } from 'node:crypto';
import { spawnSync } from 'node:child_process';
import {
  closeSync,
  existsSync,
  mkdirSync,
  openSync,
  readFileSync,
  readSync,
  readdirSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';

export class ReleaseError extends Error {}

export function fail(message) {
  throw new ReleaseError('desktop release: ' + message);
}

export function sha256Text(value) {
  return createHash('sha256').update(value).digest('hex');
}

export function sha256File(path) {
  const hash = createHash('sha256');
  const fd = openSync(path, 'r');
  const buffer = Buffer.alloc(1024 * 1024);
  try {
    let count;
    while ((count = readSync(fd, buffer, 0, buffer.length, null)) > 0) {
      hash.update(buffer.subarray(0, count));
    }
  } finally {
    closeSync(fd);
  }
  return hash.digest('hex');
}

export function canonical(value) {
  if (Array.isArray(value)) return value.map((entry) => canonical(entry));
  if (value && typeof value === 'object') {
    const result = {};
    for (const key of Object.keys(value).sort()) result[key] = canonical(value[key]);
    return result;
  }
  return value;
}

export function canonicalText(value) {
  return JSON.stringify(canonical(value));
}

export function readJson(path) {
  try {
    return JSON.parse(readFileSync(path, 'utf8'));
  } catch (error) {
    fail('Could not read ' + path + ': ' + error.message);
  }
}

export function writeJson(path, value) {
  mkdirSync(dirname(path), { recursive: true });
  writeFileSync(path, JSON.stringify(value, null, 2) + '\n');
}

export function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: options.cwd,
    env: { ...process.env, ...(options.env || {}) },
    encoding: 'utf8',
    stdio: options.capture ? 'pipe' : 'inherit',
    shell: false,
  });
  if (result.error) fail(command + ' could not run: ' + result.error.message);
  if (result.status !== 0) {
    const detail = ((result.stderr || '') + (result.stdout || '')).trim();
    fail(
      command +
        ' ' +
        args.join(' ') +
        ' exited with ' +
        result.status +
        (detail ? ': ' + detail : ''),
    );
  }
  return (result.stdout || '').trim();
}

export function runStatus(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: options.cwd,
    env: { ...process.env, ...(options.env || {}) },
    encoding: 'utf8',
    stdio: 'pipe',
    shell: false,
  });
  if (result.error) fail(command + ' could not run: ' + result.error.message);
  return { status: result.status, stdout: result.stdout || '', stderr: result.stderr || '' };
}

export function parseVersion(value) {
  const text = String(value || '')
    .trim()
    .replace(/^nod-v/, '')
    .replace(/^v/, '');
  const match = text.match(/^(\d+)\.(\d+)\.(\d+)$/);
  return match ? [Number(match[1]), Number(match[2]), Number(match[3])] : null;
}

export function versionText(parts) {
  return parts[0] + '.' + parts[1] + '.' + parts[2];
}

export function compareVersions(left, right) {
  const a = parseVersion(left);
  const b = parseVersion(right);
  if (!a || !b) fail('Cannot compare invalid versions ' + left + ' and ' + right + '.');
  for (let index = 0; index < 3; index += 1) {
    if (a[index] !== b[index]) return a[index] > b[index] ? 1 : -1;
  }
  return 0;
}

export function nextPatch(values) {
  const versions = values.map((value) => parseVersion(value)).filter(Boolean);
  if (versions.length === 0) return '0.1.0';
  versions.sort((a, b) => compareVersions(versionText(a), versionText(b)));
  const last = versions[versions.length - 1];
  return versionText([last[0], last[1], last[2] + 1]);
}

export function versionTag(version) {
  return 'nod-v' + version;
}

export function isSha(value) {
  return typeof value === 'string' && /^[a-f0-9]{40}$/.test(value);
}

export function assertVersion(value) {
  const parsed = parseVersion(value);
  if (!parsed) fail('Invalid version ' + value + '. Use MAJOR.MINOR.PATCH.');
  return versionText(parsed);
}

export function repoName(root) {
  if (process.env.GITHUB_REPOSITORY) return process.env.GITHUB_REPOSITORY;
  const remote = runStatus('git', ['remote', 'get-url', 'origin'], { cwd: root });
  if (remote.status !== 0) fail('GITHUB_REPOSITORY is not set and origin has no URL.');
  const match = remote.stdout.trim().match(/(?:github\.com[:/])([^/]+\/[^/]+?)(?:\.git)?$/);
  if (!match) fail('Could not read the GitHub repository from ' + remote.stdout.trim() + '.');
  return match[1];
}

export function git(root, args, options = {}) {
  return run('git', args, { cwd: root, capture: true, ...options });
}

export function gitStatus(root, args) {
  return runStatus('git', args, { cwd: root });
}

export function taggedVersions(root) {
  const result = gitStatus(root, ['tag', '--merged', 'HEAD', '--list', 'nod-v*', 'v*']);
  if (result.status !== 0) return [];
  const tags = result.stdout
    .split(/\r?\n/)
    .map((value) => value.trim())
    .filter((value) => parseVersion(value));
  const byVersion = new Map();
  for (const tag of tags) {
    const version = versionText(parseVersion(tag));
    const previous = byVersion.get(version);
    if (!previous || (tag.startsWith('nod-v') && !previous.startsWith('nod-v'))) {
      byVersion.set(version, tag);
    }
  }
  return [...byVersion.entries()]
    .sort((a, b) => compareVersions(b[0], a[0]))
    .map((entry) => ({ version: entry[0], tag: entry[1] }));
}

export function releaseDigest(version, source, highlights) {
  return sha256Text(canonicalText({ version, source, highlights }));
}

export function normalizeVideo(video, version, source, highlights) {
  if (video === null || video === undefined || video === '') return null;
  const value = typeof video === 'string' ? JSON.parse(video) : video;
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    fail('Video metadata must be an object or null.');
  }
  if (typeof value.url !== 'string' || !/^https:\/\//.test(value.url))
    fail('Video URL must use https.');
  const expected = releaseDigest(version, source, highlights);
  if (value.releaseSha256 && value.releaseSha256 !== expected) {
    fail(
      'Video releaseSha256 does not match this version, source and highlights (expected ' +
        expected +
        ').',
    );
  }
  return { url: value.url, releaseSha256: expected };
}

export function validateHighlights(value) {
  if (typeof value !== 'string' || !value.trim()) fail('Release highlights are required.');
  const text = value.replace(/\r\n/g, '\n').trim();
  const bytes = Buffer.byteLength(text, 'utf8');
  if (bytes > 8192) fail('Release highlights are ' + bytes + ' bytes; the limit is 8192.');
  if (text.indexOf('\u0000') !== -1) fail('Release highlights contain a null byte.');
  return text + '\n';
}

export function validateManifest(value, root) {
  if (!value || typeof value !== 'object' || Array.isArray(value)) {
    fail('desktop/release.json must be an object.');
  }
  const version = assertVersion(value.version);
  if (value.source !== 'auto' && !isSha(value.source)) {
    fail(
      'desktop/release.json needs a full 40 character source commit or auto. Run Release desktop first.',
    );
  }
  if (typeof value.previousTag !== 'string' || !value.previousTag.trim()) {
    fail('desktop/release.json needs previousTag.');
  }
  if (!parseVersion(value.previousTag))
    fail('desktop/release.json has an invalid previousTag ' + value.previousTag + '.');
  if (compareVersions(version, value.previousTag) <= 0)
    fail('The release version must be newer than previousTag.');
  const highlights = validateHighlights(value.highlights);
  const video = normalizeVideo(value.video, version, value.source, highlights);
  return { version, source: value.source, previousTag: value.previousTag, highlights, video, root };
}

export function readManifest(root) {
  const path = join(root, 'desktop', 'release.json');
  if (!existsSync(path)) fail(path + ' does not exist.');
  return validateManifest(readJson(path), root);
}

export function runtimeRefresh(date = new Date()) {
  const day = date.getUTCDay();
  const offset = (day + 6) % 7;
  const monday = new Date(
    Date.UTC(date.getUTCFullYear(), date.getUTCMonth(), date.getUTCDate() - offset),
  );
  return monday.toISOString().slice(0, 10);
}

export function readPlan(root, env = process.env) {
  const path = resolve(root, env.NOD_RELEASE_PLAN || '.local/desktop-release-plan.json');
  if (!existsSync(path)) fail(path + ' does not exist.');
  const plan = readJson(path);
  if (!plan || typeof plan !== 'object') fail(path + ' is not a release plan.');
  if (!plan.metadataSha256) fail(path + ' has no metadataSha256.');
  return plan;
}

export function verifyPlan(root, plan, expectedSha) {
  const expected = expectedSha || process.env.NOD_RELEASE_PLAN_SHA256 || plan.metadataSha256;
  if (expected && sha256Text(canonicalText({ ...plan, metadataSha256: '' })) !== expected) {
    fail('The release plan hash does not match ' + expected + '.');
  }
  const head = git(root, ['rev-parse', 'HEAD']);
  if (plan.source !== head)
    fail('The release plan is for ' + plan.source + ', but this checkout is ' + head + '.');
  if (!Array.isArray(plan.targets) || plan.targets.length === 0)
    fail('The release plan has no targets.');
  if (plan.targets.includes('darwin')) fail('macOS is not supported in this release plan.');
}

export function fileInfo(root, path) {
  const absolute = resolve(root, path);
  if (!existsSync(absolute) || !statSync(absolute).isFile()) fail(path + ' does not exist.');
  return {
    path: absolute,
    name: basename(absolute),
    bytes: statSync(absolute).size,
    sha256: sha256File(absolute),
  };
}

export function listFiles(directory) {
  if (!existsSync(directory)) fail(directory + ' does not exist.');
  const files = [];
  const visit = (current) => {
    const entries = readdirSync(current, { withFileTypes: true }).sort((a, b) =>
      a.name.localeCompare(b.name),
    );
    for (const entry of entries) {
      const path = join(current, entry.name);
      if (entry.isDirectory()) visit(path);
      else if (entry.isFile()) files.push(path);
    }
  };
  visit(directory);
  return files;
}
