import assert from 'node:assert/strict';
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash, generateKeyPairSync, verify } from 'node:crypto';
import { existsSync, mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { fileURLToPath } from 'node:url';
import { findTestedRun } from './release-gh.mjs';
import { verifyProvenance } from './release-publish.mjs';

const root = join(fileURLToPath(new URL('.', import.meta.url)), '..', '..');
const cli = join(root, '.github', 'scripts', 'desktop-release.mjs');
const prepareCli = join(root, '.github', 'scripts', 'prepare-desktop-release.mjs');

function sha256(value) {
  return createHash('sha256').update(value).digest('hex');
}

function git(directory, args) {
  return execFileSync('git', args, {
    cwd: directory,
    encoding: 'utf8',
    stdio: 'pipe',
    env: {
      ...process.env,
      GIT_AUTHOR_NAME: 'test',
      GIT_AUTHOR_EMAIL: 'test@example.com',
      GIT_COMMITTER_NAME: 'test',
      GIT_COMMITTER_EMAIL: 'test@example.com',
    },
  }).trim();
}

const updateKeys = generateKeyPairSync('ed25519');
const updatePrivateKey = updateKeys.privateKey.export({ type: 'pkcs8', format: 'pem' });
const updatePublicKey = updateKeys.publicKey
  .export({ type: 'spki', format: 'der' })
  .subarray(-32)
  .toString('base64');

function repository(t) {
  const directory = mkdtempSync(join(tmpdir(), 'nod-release-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  execFileSync('git', ['init', '-b', 'main'], { cwd: directory, stdio: 'ignore' });
  git(directory, ['config', 'user.name', 'test']);
  git(directory, ['config', 'user.email', 'test@example.com']);
  writeManifest(directory, '0.1.0', 'v0.0.0');
  git(directory, ['add', '-A']);
  git(directory, ['commit', '-m', 'initial']);
  git(directory, ['tag', 'v0.1.0']);
  writeManifest(directory, '0.1.1', 'v0.1.0');
  git(directory, ['add', '-A']);
  git(directory, ['commit', '-m', 'previous']);
  git(directory, ['tag', 'v0.1.1']);
  return directory;
}

function writeManifest(directory, version, previousTag) {
  const manifest = {
    version,
    previousTag,
    source: 'auto',
    highlights: '## Test\n\nA release for the test fixture.',
    video: null,
  };
  mkdirSync(join(directory, 'desktop'), { recursive: true });
  writeFileSync(join(directory, 'desktop', 'update-signing-key.pub'), updatePublicKey + '\n');
  writeFileSync(
    join(directory, 'desktop', 'release.json'),
    JSON.stringify(manifest, null, 2) + '\n',
  );
}

function runNode(directory, script, args, env = {}) {
  const output = join(directory, 'github-output.txt');
  writeFileSync(output, '');
  const result = spawnSync(process.execPath, [script, ...args], {
    cwd: directory,
    encoding: 'utf8',
    env: {
      ...process.env,
      GH_TOKEN: '',
      GITHUB_TOKEN: '',
      GITHUB_REPOSITORY: 'amr-ahmed-exe/nod',
      GITHUB_OUTPUT: output,
      NOD_SIGNING_MODE: 'self-signed',
      NOD_UPDATE_SIGNING_KEY: updatePrivateKey,
      ...env,
    },
  });
  return {
    status: result.status,
    stdout: (result.stdout || '').trim(),
    stderr: (result.stderr || '').trim(),
    output: existsSync(output) ? readFileSync(output, 'utf8') : '',
  };
}

function readOutputs(output) {
  const result = new Map();
  for (const line of output.split(/\r?\n/)) {
    const index = line.indexOf('=');
    if (index > 0) result.set(line.slice(0, index), line.slice(index + 1));
  }
  return result;
}

function writeAssets(directory) {
  const windows = join(directory, 'dist', 'windows');
  const linux = join(directory, 'dist', 'linux');
  const runtime = join(directory, '.local', 'windows-runtime');
  mkdirSync(windows, { recursive: true });
  mkdirSync(linux, { recursive: true });
  mkdirSync(runtime, { recursive: true });
  for (const name of [
    'nod-Setup-x64.exe',
    'nod-windows-x86_64.exe',
    'nod-windows-x86_64.zip',
    'nod-install.ps1',
    'nod-install.sh',
    'signing.cer',
  ]) {
    writeFileSync(join(windows, name), 'windows ' + name + '\n');
  }
  for (const name of [
    'nod-linux-x86_64',
    'nod-linux-x86_64.tar.gz',
    'nod-linux-x86_64.deb',
    'nod-linux-x86_64-headless',
    'nod-linux-x86_64-headless.tar.gz',
    'nod-install.sh',
  ]) {
    writeFileSync(join(linux, name), 'linux ' + name + '\n');
  }
  mkdirSync(join(directory, 'dist', 'android'), { recursive: true });
  writeFileSync(join(directory, 'dist', 'android', 'nod-android-arm64.apk'), 'apk\n');
  const archive = join(runtime, 'nod-Runtime-win32-x64.tar.gz');
  writeFileSync(archive, 'runtime archive\n');
  const descriptor = {
    version: 1,
    platform: 'win32-x64',
    images: [{ name: 'workspace' }, { name: 'browser' }],
    guest: {
      file: 'guest.tar.gz',
      bytes: readFileSync(archive).length,
      expandedBytes: readFileSync(archive).length + 100,
      sha256: sha256(readFileSync(archive)),
    },
    fingerprint: 'abcdef123456',
  };
  writeFileSync(
    join(runtime, 'runtime-win32-x64-' + descriptor.fingerprint + '.json'),
    JSON.stringify(descriptor, null, 2),
  );
  writeFileSync(join(runtime, 'runtime-win32-x64.json'), JSON.stringify(descriptor, null, 2));
}

test('plan uses the latest tag and the manifest version', async (t) => {
  const directory = repository(t);
  writeManifest(directory, '0.2.0', 'v0.1.1');
  git(directory, ['add', '-A']);
  git(directory, ['commit', '-m', 'prepare']);
  const result = runNode(directory, cli, ['plan']);
  assert.equal(result.status, 0, result.stderr);
  const outputs = readOutputs(result.output);
  assert.equal(outputs.get('version'), '0.2.0');
  assert.equal(outputs.get('tag'), 'nod-v0.2.0');
  assert.equal(outputs.get('previous_tag'), 'v0.1.1');
  assert.equal(outputs.get('release_needed'), 'true');
  const plan = JSON.parse(
    readFileSync(join(directory, '.local', 'desktop-release-plan.json'), 'utf8'),
  );
  assert.equal(plan.source, git(directory, ['rev-parse', 'HEAD']));
  assert.equal(plan.preparedFrom, plan.source);
});

test('prepare pins the next version and source commit', async (t) => {
  const directory = repository(t);
  writeManifest(directory, '0.2.0', 'v0.1.1');
  writeFileSync(join(directory, 'highlights.md'), '## Test\n\nPrepared highlights.');
  const result = runNode(directory, prepareCli, [], {
    NOD_PREPARE_HIGHLIGHTS_FILE: 'highlights.md',
    NOD_PREPARE_WRITE: 'true',
  });
  assert.equal(result.status, 0, result.stderr);
  const outputs = readOutputs(result.output);
  assert.equal(outputs.get('version'), '0.2.0');
  assert.equal(outputs.get('tag'), 'nod-v0.2.0');
  const manifest = JSON.parse(readFileSync(join(directory, 'desktop', 'release.json'), 'utf8'));
  assert.equal(manifest.version, '0.2.0');
  assert.equal(manifest.previousTag, 'v0.1.1');
  assert.equal(manifest.source, git(directory, ['rev-parse', 'HEAD']));
  assert.equal(manifest.video, null);
  const notes = readFileSync(join(directory, '.local', 'nod-release-notes.md'), 'utf8');
  assert.match(notes, /Merging this pull request starts Build desktop release/);
});

test('stage produces the Windows and Linux release contract', async (t) => {
  const directory = repository(t);
  writeManifest(directory, '0.2.0', 'v0.1.1');
  writeAssets(directory);
  const plan = runNode(directory, cli, ['plan']);
  assert.equal(plan.status, 0, plan.stderr);
  const stage = runNode(directory, cli, ['stage-all'], {
    NOD_WINDOWS_DIR: 'dist/windows',
    NOD_LINUX_DIR: 'dist/linux',
    NOD_RUNTIME_DIR: '.local/windows-runtime',
  });
  assert.equal(stage.status, 0, stage.stderr);
  const outputs = readOutputs(stage.output);
  assert.equal(outputs.get('version'), '0.2.0');
  assert.equal(outputs.get('tag'), 'nod-v0.2.0');
  assert.equal(outputs.get('runtime_fingerprint'), 'abcdef123456');
  const files = JSON.parse(
    readFileSync(join(directory, '.local', 'release-files.json'), 'utf8'),
  ).map((entry) => entry.name);
  for (const name of [
    'nod-Setup-x64.exe',
    'nod-windows-x86_64.exe',
    'nod-windows-x86_64.zip',
    'nod-Runtime-win32-x64.tar.gz',
    'runtime-win32-x64-abcdef123456.json',
    'runtime-win32-x64.json',
    'nod-install.ps1',
    'signing.cer',
    'nod-linux-x86_64',
    'nod-linux-x86_64.tar.gz',
    'nod-linux-x86_64.deb',
    'nod-linux-x86_64-headless.tar.gz',
    'nod-install.sh',
    'nod-android-arm64.apk',
    'release.json',
    'release-win32-x64.json',
    'release-linux-x64.json',
    'update.json',
    'update-win32-x64.json',
  ]) {
    assert.ok(files.includes(name), name + ' is missing from the release.');
  }
  assert.ok(files.length <= 30);
  const release = JSON.parse(
    readFileSync(join(directory, 'dist', 'desktop', 'release.json'), 'utf8'),
  );
  assert.equal(release.version, '0.2.0');
  assert.equal(release.source, git(directory, ['rev-parse', 'HEAD']));
  assert.equal(release.platform, 'win32-x64');
  assert.equal(release.installer.file, 'nod-Setup-x64.exe');
  assert.equal(release.runtime.fingerprint, 'abcdef123456');
  const update = JSON.parse(
    readFileSync(join(directory, 'dist', 'desktop', 'update.json'), 'utf8'),
  );
  assert.match(update.url, /\/nod-v0\.2\.0\/nod-Setup-x64\.exe$/);
  const sums = readFileSync(join(directory, 'dist', 'desktop', 'SHA256SUMS'), 'utf8');
  const signature = readFileSync(join(directory, 'dist', 'desktop', 'SHA256SUMS.sig'), 'utf8');
  assert.ok(
    verify(null, Buffer.from(sums), updateKeys.publicKey, Buffer.from(signature.trim(), 'base64')),
  );
  assert.ok(
    JSON.parse(stage.stdout.slice(stage.stdout.indexOf('{'))).assets.includes('SHA256SUMS.sig'),
  );
  assert.match(
    sums,
    new RegExp('^' + sha256('windows nod-Setup-x64.exe\n') + '  nod-Setup-x64.exe$', 'm'),
  );
  const line = new RegExp('^' + sha256('apk\n') + '  nod-android-arm64\\.apk$', 'm');
  assert.match(sums, line);
  assert.match(readFileSync(join(directory, '.local', 'release-SHA256SUMS'), 'utf8'), line);
});

test('stage refuses to publish without the update signing key that matches the app', async (t) => {
  const directory = repository(t);
  writeManifest(directory, '0.2.0', 'v0.1.1');
  writeAssets(directory);
  assert.equal(runNode(directory, cli, ['plan']).status, 0);
  const paths = {
    NOD_WINDOWS_DIR: 'dist/windows',
    NOD_LINUX_DIR: 'dist/linux',
    NOD_RUNTIME_DIR: '.local/windows-runtime',
  };
  const missing = runNode(directory, cli, ['stage-all'], { ...paths, NOD_UPDATE_SIGNING_KEY: '' });
  assert.notEqual(missing.status, 0);
  assert.match(missing.stderr, /NOD_UPDATE_SIGNING_KEY is not set/);
  const other = generateKeyPairSync('ed25519').privateKey.export({ type: 'pkcs8', format: 'pem' });
  const wrong = runNode(directory, cli, ['stage-all'], { ...paths, NOD_UPDATE_SIGNING_KEY: other });
  assert.notEqual(wrong.status, 0);
  assert.match(wrong.stderr, /does not match desktop\/update-signing-key\.pub/);
  assert.doesNotMatch(wrong.stderr + wrong.stdout, /PRIVATE KEY/);
});

test('stage rejects a changed plan and a mismatched runtime', async (t) => {
  const directory = repository(t);
  writeAssets(directory);
  const plan = runNode(directory, cli, ['plan']);
  assert.equal(plan.status, 0, plan.stderr);
  const planPath = join(directory, '.local', 'desktop-release-plan.json');
  const original = JSON.parse(readFileSync(planPath, 'utf8'));
  writeFileSync(planPath, JSON.stringify({ ...original, version: '9.9.9' }, null, 2) + '\n');
  const tampered = runNode(directory, cli, ['stage-all'], {
    NOD_WINDOWS_DIR: 'dist/windows',
    NOD_LINUX_DIR: 'dist/linux',
    NOD_RUNTIME_DIR: '.local/windows-runtime',
    NOD_RELEASE_PLAN_SHA256: original.metadataSha256,
  });
  assert.notEqual(tampered.status, 0);
  assert.match(tampered.stderr, /release plan hash/);

  const planAgain = runNode(directory, cli, ['plan']);
  assert.equal(planAgain.status, 0, planAgain.stderr);
  writeFileSync(
    join(directory, '.local', 'windows-runtime', 'nod-Runtime-win32-x64.tar.gz'),
    'tampered runtime\n',
  );
  const mismatch = runNode(directory, cli, ['stage-all'], {
    NOD_WINDOWS_DIR: 'dist/windows',
    NOD_LINUX_DIR: 'dist/linux',
    NOD_RUNTIME_DIR: '.local/windows-runtime',
  });
  assert.notEqual(mismatch.status, 0);
  assert.match(mismatch.stderr, /does not match its descriptor hash/);
});

test('a release reuses only a passing CI run of the exact same tree', () => {
  const trees = { pr: 'tree-a', older: 'tree-b', failed: 'tree-a' };
  const treeOf = (sha) => trees[sha] || null;
  const runs = [
    { databaseId: 1, headSha: 'failed', conclusion: 'failure' },
    { databaseId: 2, headSha: 'older', conclusion: 'success' },
    { databaseId: 3, headSha: 'pr', conclusion: 'success' },
  ];
  assert.equal(findTestedRun(runs, treeOf, 'tree-a').databaseId, 3);
  assert.equal(findTestedRun(runs, treeOf, 'tree-c'), null);
  assert.equal(findTestedRun(runs.slice(0, 1), treeOf, 'tree-a'), null);
});

test('prepare can leave the source to the merge commit', async (t) => {
  const directory = repository(t);
  const highlights = join(directory, 'highlights.md');
  writeFileSync(highlights, '## Test\n\nA release for the test fixture.\n');
  const prepared = runNode(
    directory,
    join(root, '.github', 'scripts', 'prepare-desktop-release.mjs'),
    [],
    {
      NOD_PREPARE_VERSION: '0.2.0',
      NOD_PREPARE_SOURCE: 'auto',
      NOD_PREPARE_HIGHLIGHTS_FILE: highlights,
      NOD_PREPARE_WRITE: 'true',
    },
  );
  assert.equal(prepared.status, 0, prepared.stderr);
  const manifest = JSON.parse(readFileSync(join(directory, 'desktop', 'release.json'), 'utf8'));
  assert.equal(manifest.source, 'auto');
  assert.equal(manifest.version, '0.2.0');
});

test('provenance subjects must match the staged bytes', async (t) => {
  const directory = mkdtempSync(join(tmpdir(), 'nod-provenance-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const stage = join(directory, 'dist', 'desktop');
  mkdirSync(stage, { recursive: true });
  const name = 'nod-Setup-x64.exe';
  writeFileSync(join(stage, name), 'installer\n');
  const statement = {
    subject: [{ name, digest: { sha256: sha256('installer\n') } }],
  };
  const bundle = join(directory, 'bundle.json');
  writeFileSync(
    bundle,
    JSON.stringify({
      dsseEnvelope: { payload: Buffer.from(JSON.stringify(statement)).toString('base64') },
    }),
  );
  verifyProvenance(directory, bundle);
  writeFileSync(join(stage, name), 'replaced\n');
  assert.throws(() => verifyProvenance(directory, bundle), /does not match the staged file/);
});

test('no release is staged without the Android app', async (t) => {
  const directory = repository(t);
  writeManifest(directory, '0.2.0', 'v0.1.1');
  writeAssets(directory);
  assert.equal(runNode(directory, cli, ['plan']).status, 0);
  const paths = {
    NOD_WINDOWS_DIR: 'dist/windows',
    NOD_LINUX_DIR: 'dist/linux',
    NOD_RUNTIME_DIR: '.local/windows-runtime',
  };
  const refused = (reason) => {
    const stage = runNode(directory, cli, ['stage-all'], paths);
    assert.notEqual(stage.status, 0);
    assert.match(stage.stderr, reason);
    for (const path of [
      ['dist', 'desktop', 'SHA256SUMS'],
      ['.local', 'release-SHA256SUMS'],
      ['.local', 'nod-release-notes.md'],
    ]) {
      assert.ok(!existsSync(join(directory, ...path)), path.join('/') + ' was written.');
    }
  };
  rmSync(join(directory, 'dist', 'android', 'nod-android-arm64.apk'));
  refused(/Android app is missing: nod-android-arm64\.apk/);
  rmSync(join(directory, 'dist', 'android'), { recursive: true });
  refused(/dist.android does not exist/);
});

test('a release APK with another certificate or identity fails the release', (t) => {
  const directory = mkdtempSync(join(tmpdir(), 'nod-apk-'));
  t.after(() => rmSync(directory, { recursive: true, force: true }));
  const bash =
    process.platform === 'win32'
      ? join(process.env.ProgramFiles, 'Git', 'bin', 'bash.exe')
      : 'bash';
  const put = (path, text) => {
    mkdirSync(join(directory, path, '..'), { recursive: true });
    writeFileSync(join(directory, path), text, { mode: 0o755 });
  };
  for (const name of ['sign-apk.sh', 'sign-release-apk.sh']) {
    put('mobile/scripts/' + name, readFileSync(join(root, 'mobile', 'scripts', name), 'utf8'));
  }
  put('mobile/src-tauri/gen/android/app/build/outputs/apk/app-arm64-release-unsigned.apk', 'apk');
  put('sdk/build-tools/36.0.0/zipalign', '#!/usr/bin/env bash\ncp "${@: -2:1}" "${@: -1}"\n');
  const certificate = 'ab'.repeat(32);
  put(
    'sdk/build-tools/36.0.0/apksigner',
    '#!/usr/bin/env bash\n' +
      'if [ "$1" = verify ]; then echo "Signer #1 certificate SHA-256 digest: ' +
      certificate +
      '"; fi\n',
  );
  const sign = (expected) =>
    spawnSync(bash, ['mobile/scripts/sign-apk.sh', 'arm64', 'signed.apk', 'key.p12', 'nod'], {
      cwd: directory,
      encoding: 'utf8',
      env: { ...process.env, ANDROID_HOME: 'sdk', NOD_ANDROID_CERT_SHA256: expected },
    });
  const signed = join(directory, 'signed.apk');
  const right = sign(certificate.toUpperCase().match(/../g).join(':'));
  assert.equal(right.status, 0, right.stderr);
  assert.ok(existsSync(signed));
  const wrong = sign('cd'.repeat(32));
  assert.notEqual(wrong.status, 0);
  assert.match(wrong.stderr, /not the expected/);
  assert.ok(!existsSync(signed));

  put(
    'sdk/build-tools/36.0.0/aapt2',
    "#!/usr/bin/env bash\necho \"package: name='$APK_NAME' versionCode='5001' versionName='0.5.1' x=''\"\n",
  );
  const release = (name) =>
    spawnSync(bash, ['mobile/scripts/sign-release-apk.sh', 'out/release.apk'], {
      cwd: directory,
      encoding: 'utf8',
      env: {
        ...process.env,
        ANDROID_HOME: 'sdk',
        APK_NAME: name,
        NOD_DESKTOP_VERSION: '0.5.1',
        NOD_ANDROID_KEYSTORE_BASE64: Buffer.from('key').toString('base64'),
        NOD_ANDROID_KEYSTORE_PASSWORD: 'password',
        NOD_ANDROID_CERT_SHA256: certificate,
      },
    });
  const released = release('io.github.amrahmedexe.nod');
  assert.equal(released.status, 0, released.stderr);
  const preview = release('io.github.amrahmedexe.nod.preview');
  assert.notEqual(preview.status, 0);
  assert.match(preview.stderr, /The APK is not package: name='io\.github\.amrahmedexe\.nod'/);
});
