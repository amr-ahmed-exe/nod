import { copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, statSync } from 'node:fs';
import { basename, join } from 'node:path';
import {
  fail,
  listFiles,
  parseVersion,
  readPlan,
  run,
  runStatus,
  sha256File,
  verifyPlan,
} from './release-lib.mjs';
import {
  assetMap,
  checkRemote,
  getLatest,
  getRelease,
  gh,
  ghStatus,
  tagCommit,
} from './release-gh.mjs';
import { ANDROID_APP } from './release-platforms.mjs';

function provenanceStatement(path) {
  const bundle = JSON.parse(readFileSync(path, 'utf8'));
  const envelope = bundle.dsseEnvelope || bundle.dsse_envelope;
  if (!envelope || typeof envelope.payload !== 'string') {
    fail('The provenance bundle has no DSSE payload.');
  }
  let statement;
  try {
    statement = JSON.parse(Buffer.from(envelope.payload, 'base64').toString('utf8'));
  } catch (error) {
    fail('The provenance bundle payload is not valid JSON: ' + error.message);
  }
  if (!Array.isArray(statement.subject) || statement.subject.length === 0) {
    fail('The provenance bundle has no subjects.');
  }
  return statement;
}

export function verifyProvenance(root, path) {
  const statement = provenanceStatement(path);
  for (const subject of statement.subject) {
    const name = String(subject.name || '')
      .split(/[\\/]/)
      .pop();
    const digest = subject.digest && subject.digest.sha256;
    if (!name || typeof digest !== 'string' || !/^[a-f0-9]{64}$/.test(digest)) {
      fail('The provenance bundle has an invalid subject.');
    }
    const file = join(root, 'dist', 'desktop', name);
    if (!existsSync(file))
      fail('The provenance subject ' + name + ' is missing from the staged release.');
    if (sha256File(file) !== digest)
      fail('The provenance subject ' + name + ' does not match the staged file.');
  }
}

export function copyProvenance(root, env = process.env) {
  if (!root) fail('copyProvenance needs a repository root.');
  const source = env.NOD_RELEASE_ATTESTATION;
  const privateRepo = String(env.NOD_PRIVATE_REPO || '').toLowerCase() === 'true';
  const privateAttestations = String(env.NOD_PRIVATE_ATTESTATIONS || '').toLowerCase() === 'true';
  if (!source) {
    if (privateRepo && !privateAttestations) return;
    fail('The provenance bundle is missing. Run the attest step first.');
  }
  if (!existsSync(source)) fail('The provenance bundle ' + source + ' does not exist.');
  verifyProvenance(root, source);
  copyFileSync(source, join(root, 'dist', 'desktop', 'nod-release.sigstore.json'));
}

function checkLatest(repo, plan) {
  const latest = getLatest(repo);
  if (latest && latest.tag_name && parseVersion(plan.version)) {
    const comparison = parseVersion(plan.version);
    const current = parseVersion(latest.tag_name);
    if (current) {
      const newer =
        current[0] > comparison[0] ||
        (current[0] === comparison[0] && current[1] > comparison[1]) ||
        (current[0] === comparison[0] &&
          current[1] === comparison[1] &&
          current[2] > comparison[2]);
      if (newer)
        fail('Release ' + plan.tag + ' is older than the latest release ' + latest.tag_name + '.');
    }
  }
}

async function downloadStatus(url) {
  const head = await fetch(url, { method: 'HEAD', redirect: 'follow' });
  if (head.ok) return head;
  const range = await fetch(url, { headers: { Range: 'bytes=0-0' }, redirect: 'follow' });
  if (range.ok || range.status === 206) return range;
  return head;
}

async function verifyDownloads(root, repo, plan, release) {
  const remote = assetMap(release);
  for (const entry of remote.values()) {
    const response = await downloadStatus(entry.url);
    if (!(response.ok || response.status === 206)) {
      fail('Release asset ' + entry.name + ' is not downloadable (' + response.status + ').');
    }
  }
  const directory = join(root, '.local', 'verify-downloads');
  rmSync(directory, { recursive: true, force: true });
  mkdirSync(directory, { recursive: true });
  const files = listFiles(join(root, 'dist', 'desktop'))
    .map((path) => basename(path))
    .filter(
      (name) => name !== 'nod-Runtime-win32-x64.tar.gz' && name !== 'nod-release.sigstore.json',
    );
  for (const name of files) {
    run('gh', [
      'release',
      'download',
      plan.tag,
      '--repo',
      repo,
      '--pattern',
      name,
      '--dir',
      directory,
      '--clobber',
    ]);
    if (sha256File(join(directory, name)) !== sha256File(join(root, 'dist', 'desktop', name))) {
      fail('Downloaded release asset ' + name + ' has the wrong hash.');
    }
  }
  console.log('Verified ' + files.length + ' downloaded release assets.');
}

export async function publishRelease(root, repo, plan) {
  checkLatest(repo, plan);
  gh(['release', 'edit', plan.tag, '--repo', repo, '--draft=false', '--latest']);
  const deadline = Date.now() + 300000;
  let latest = null;
  while (Date.now() < deadline) {
    latest = getLatest(repo);
    if (latest && latest.tag_name === plan.tag) break;
    await new Promise((resolveWait) => setTimeout(resolveWait, 5000));
  }
  if (!latest || latest.tag_name !== plan.tag) {
    fail('GitHub did not promote ' + plan.tag + ' to the latest release within five minutes.');
  }
  const release = checkRemote(root, repo, plan, true);
  await verifyDownloads(root, repo, plan, release);
}

function createDraft(repo, plan, notes) {
  if (tagCommit(repo, plan.tag)) {
    fail(
      'Tag ' + plan.tag + ' exists without a GitHub release. Delete it or choose a new version.',
    );
  }
  gh([
    'release',
    'create',
    plan.tag,
    '--repo',
    repo,
    '--target',
    plan.source,
    '--title',
    'Nod v' + plan.version,
    '--notes-file',
    notes,
    '--draft',
  ]);
  console.log('Created draft ' + plan.tag + '.');
}

function uploadMissing(root, repo, plan, release) {
  const remote = assetMap(release);
  const directory = join(root, 'dist', 'desktop');
  for (const [name] of remote) {
    const optional = name === ANDROID_APP || /^runtime-win32-x64-.+\.json$/.test(name);
    if (optional && !existsSync(join(directory, name))) {
      gh(['release', 'delete-asset', plan.tag, name, '--repo', repo, '-y']);
      remote.delete(name);
    }
  }
  const pending = [];
  for (const path of listFiles(directory)) {
    const name = basename(path);
    const entry = remote.get(name);
    if (entry) {
      if (entry.sha256 === sha256File(path) && entry.bytes === statSync(path).size) continue;
      gh(['release', 'delete-asset', plan.tag, name, '--repo', repo, '-y']);
    }
    pending.push(path);
  }
  for (let index = 0; index < pending.length; index += 10) {
    gh(['release', 'upload', plan.tag, ...pending.slice(index, index + 10), '--repo', repo]);
  }
  if (pending.length === 0) console.log('All staged assets already match the draft.');
}

export async function waitForDigests(root, repo, plan, timeoutMs = 300000) {
  const directory = join(root, 'dist', 'desktop');
  const local = new Map(
    listFiles(directory).map((path) => [
      basename(path),
      { bytes: statSync(path).size, sha256: sha256File(path) },
    ]),
  );
  const deadline = Date.now() + timeoutMs;
  let last = '';
  while (Date.now() < deadline) {
    const release = getRelease(repo, plan.tag);
    if (!release) fail('Release ' + plan.tag + ' disappeared.');
    const remote = assetMap(release);
    const missing = [];
    for (const [name, expected] of local.entries()) {
      const current = remote.get(name);
      if (!current || current.bytes !== expected.bytes || current.sha256 !== expected.sha256)
        missing.push(name);
    }
    if (missing.length === 0) return release;
    last = missing.join(', ');
    await new Promise((resolveWait) => setTimeout(resolveWait, 5000));
  }
  fail('GitHub did not report matching digests within five minutes: ' + last);
}

async function waitForRelease(repo, tag) {
  for (let attempt = 0; attempt < 8; attempt += 1) {
    await new Promise((resolve) => setTimeout(resolve, 1500));
    const release = getRelease(repo, tag);
    if (release) return release;
  }
  return null;
}

export async function draftRelease(root, env = process.env) {
  const plan = readPlan(root, env);
  verifyPlan(root, plan);
  if (plan.releaseNeeded === false) {
    console.log('Release ' + plan.tag + ' is already published.');
    return;
  }
  copyProvenance(root, env);
  const notes = join(root, '.local', 'nod-release-notes.md');
  if (!existsSync(notes)) fail('The release notes are missing: ' + notes);
  let release = getRelease(plan.repository, plan.tag);
  if (release && !release.draft) {
    checkRemote(root, plan.repository, plan, true);
    console.log('Release ' + plan.tag + ' is already published and matches these assets.');
    return;
  }
  if (!release) createDraft(plan.repository, plan, notes);
  release = getRelease(plan.repository, plan.tag);
  if (!release) release = await waitForRelease(plan.repository, plan.tag);
  if (!release || !release.draft) fail('Release ' + plan.tag + ' was not created as a draft.');
  uploadMissing(root, plan.repository, plan, release);
  await waitForDigests(root, plan.repository, plan);
  if (String(env.NOD_PUBLISH_RELEASE || '').toLowerCase() !== 'true') {
    console.log('Draft ' + plan.tag + ' is ready to publish.');
    return;
  }
  try {
    await publishRelease(root, plan.repository, plan);
    console.log('Published ' + plan.tag + '.');
  } catch (error) {
    const result = runStatus('gh', [
      'release',
      'edit',
      plan.tag,
      '--repo',
      plan.repository,
      '--draft=true',
    ]);
    const suffix =
      result.status === 0
        ? ' The release was returned to draft.'
        : ' The release could not be returned to draft.';
    fail(error.message + suffix);
  }
}
