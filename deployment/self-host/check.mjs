import assert from 'node:assert/strict';
import { spawn } from 'node:child_process';
import { randomBytes, randomUUID } from 'node:crypto';
import { constants } from 'node:fs';
import { cp, mkdir, mkdtemp, readFile, rm, writeFile } from 'node:fs/promises';
import { createServer } from 'node:net';
import http from 'node:http';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';

const bundle = process.argv[2] && resolve(process.argv[2]);
const scratch = await mkdtemp(join(tmpdir(), 'nod-host-check-'));
let directory = bundle
  ? join(scratch, 'installation')
  : fileURLToPath(new URL('.', import.meta.url));
if (bundle) await cp(bundle, directory, { recursive: true, mode: constants.COPYFILE_FICLONE });
let project = `nod-check-${randomUUID()}`;
let envFile = join(bundle ? directory : scratch, '.env');
const installations = [];
const baseEnvironment = Object.fromEntries(
  ['PATH', 'DOCKER_HOST', 'DOCKER_CONTEXT', 'DOCKER_CONFIG', 'HOME', 'TMPDIR'].flatMap((name) =>
    process.env[name] ? [[name, process.env[name]]] : [],
  ),
);

const freePort = () =>
  new Promise((resolve, reject) => {
    const listener = createServer();
    listener.once('error', reject);
    listener.listen(0, '127.0.0.1', () => {
      const port = listener.address().port;
      listener.close(() => resolve(port));
    });
  });

const port = await freePort();
const origin = `http://localhost:${port}`;
const sleep = (ms) => new Promise((resolve) => setTimeout(resolve, ms));

const command = (args, input, executable = 'docker') =>
  new Promise((resolve, reject) => {
    const child = spawn(executable, args, {
      cwd: directory,
      env: environment,
      stdio: ['pipe', 'pipe', 'pipe'],
    });
    const output = [];
    const errors = [];
    child.stdout.on('data', (chunk) => output.push(chunk));
    child.stderr.on('data', (chunk) => errors.push(chunk));
    child.on('error', reject);
    child.on('exit', (code) =>
      code === 0
        ? resolve(Buffer.concat(output).toString())
        : reject(new Error(`Hosting check failed (${code}): ${Buffer.concat(errors).toString()}`)),
    );
    child.stdin.on('error', () => {});
    child.stdin.end(input);
  });

const environment = {
  ...baseEnvironment,
  COMPOSE_PROJECT_NAME: project,
  PORT: String(port),
  NOD_PUBLIC_URL: origin,
  NOD_BIND_ADDRESS: '127.0.0.1',
  NOD_IMAGE_TAG: process.env.NOD_IMAGE_TAG || 'local',
};
if (process.env.NOD_SOURCE_REVISION)
  environment.NOD_SOURCE_REVISION = process.env.NOD_SOURCE_REVISION;

const compose = (...args) =>
  command([
    'compose',
    '--project-directory',
    directory,
    '--file',
    join(directory, 'compose.yaml'),
    '--env-file',
    envFile,
    ...args,
  ]);

const shell = (...args) => command(args, undefined, 'sh');

async function writeEnvironment(path, token, projectName, listenPort, vault) {
  const example = await readFile(join(directory, '.env.example'), 'utf8');
  let database = randomBytes(24).toString('hex');
  try {
    const existing = await readFile(path, 'utf8');
    const saved = existing.match(/^NOD_DATABASE_PASSWORD=(.+)$/m)?.[1];
    if (saved) database = saved;
  } catch {}
  const managed = new Set([
    'COMPOSE_PROJECT_NAME',
    'PORT',
    'NOD_BIND_ADDRESS',
    'NOD_PUBLIC_URL',
    'NOD_AUTH_TOKEN',
    'NOD_VAULT_KEY',
    'NOD_DATABASE_PASSWORD',
    'NOD_IMAGE_TAG',
    'NOD_ANALYTICS_ENABLED',
    'NOD_FEEDBACK_ENABLED',
    'NOD_COMPOSIO_PROXY_URL',
  ]);
  const lines = example
    .split(/\r?\n/)
    .filter((line) => !managed.has(line.split('=')[0].trim()))
    .filter((line) => line.length > 0);
  lines.push(
    `COMPOSE_PROJECT_NAME=${projectName}`,
    `PORT=${listenPort}`,
    'NOD_BIND_ADDRESS=127.0.0.1',
    `NOD_PUBLIC_URL=http://localhost:${listenPort}`,
    `NOD_AUTH_TOKEN=${token}`,
    `NOD_VAULT_KEY=${vault}`,
    `NOD_DATABASE_PASSWORD=${database}`,
    `NOD_IMAGE_TAG=${environment.NOD_IMAGE_TAG}`,
    'NOD_ANALYTICS_ENABLED=false',
    'NOD_FEEDBACK_ENABLED=false',
    'NOD_COMPOSIO_PROXY_URL=',
    '',
  );
  await writeFile(path, lines.join('\n'), { mode: 0o600 });
}

const api = (base, token, path, options = {}) =>
  fetch(base + path, {
    ...options,
    headers: {
      ...(token ? { authorization: `Bearer ${token}` } : {}),
      ...(options.body ? { 'content-type': 'application/json' } : {}),
      ...(options.headers ?? {}),
    },
    signal: AbortSignal.timeout(options.timeout ?? 60_000),
  });

async function waitReady(base, token, timeout = 180_000) {
  const deadline = Date.now() + timeout;
  while (Date.now() < deadline) {
    try {
      const response = await api(base, token, '/api/health', { timeout: 10_000 });
      if (response.ok && (await response.json()).runtimeReady === true) return;
    } catch {}
    await sleep(500);
  }
  throw new Error('The Nod server did not become ready.');
}

function wrongHostStatus(port, headers) {
  return new Promise((resolve, reject) => {
    const request = http.request(
      {
        hostname: '127.0.0.1',
        port,
        path: '/api/session',
        method: 'GET',
        headers,
        timeout: 10_000,
      },
      (response) => {
        response.resume();
        response.on('end', () => resolve(response.statusCode));
      },
    );
    request.on('error', reject);
    request.on('timeout', () => request.destroy(new Error('Host check timed out.')));
    request.end();
  });
}

try {
  let originalToken;
  let vault;
  if (bundle) {
    await shell('setup.sh');
    envFile = join(directory, '.env');
    const generated = await readFile(envFile, 'utf8');
    originalToken = generated.match(/^NOD_AUTH_TOKEN=(.+)$/m)?.[1];
    vault = generated.match(/^NOD_VAULT_KEY=(.+)$/m)?.[1];
    assert.ok(originalToken);
    assert.ok(vault);
    await writeEnvironment(envFile, originalToken, project, port, vault);
    await shell('install.sh');
  } else {
    originalToken = randomBytes(32).toString('base64url');
    vault = randomBytes(32).toString('base64');
    environment.NOD_ENV_FILE = envFile;
    await writeEnvironment(envFile, originalToken, project, port, vault);
    await compose('up', '-d', '--build', '--wait', '--wait-timeout', '300');
  }
  installations.push({ directory, envFile, project });
  await waitReady(origin, originalToken);
  assert.equal((await api(origin, undefined, '/api/session')).status, 401);
  assert.equal((await api(origin, 'synthetic-invalid-token', '/api/session')).status, 401);
  assert.equal(
    (
      await api(origin, originalToken, '/api/session', {
        headers: { origin: 'https://untrusted.invalid' },
      })
    ).status,
    403,
  );
  assert.equal(
    await wrongHostStatus(port, {
      authorization: `Bearer ${originalToken}`,
      host: 'untrusted.invalid',
    }),
    403,
  );

  const login = await api(origin, undefined, '/api/access', {
    method: 'POST',
    headers: { origin },
    body: JSON.stringify({ key: originalToken }),
  });
  assert.equal(login.status, 204);
  const cookie = login.headers.get('set-cookie');
  assert.match(cookie, /HttpOnly/);
  assert.match(cookie, /SameSite=Strict/);
  const session = await api(origin, undefined, '/api/session', {
    headers: { cookie: cookie.split(';')[0] },
  });
  assert.equal(session.status, 200);
  console.log('Shell PORT override, Bearer, web cookie, and Host/Origin authentication passed.');

  const providerKeys = ['OPENAI_API_KEY', 'ANTHROPIC_API_KEY', 'GEMINI_API_KEY'];
  const providerEnvironment = Object.fromEntries(
    providerKeys.map((key) => [key, `synthetic-${randomBytes(24).toString('hex')}`]),
  );
  const savedEnvironment = await readFile(envFile, 'utf8');
  const contains = (service, key) =>
    compose('exec', '-T', service, 'sh', '-c', `test -n "\${${key}}"`).then(
      () => true,
      () => false,
    );
  const missing = (service, key) =>
    compose('exec', '-T', service, 'sh', '-c', `test -z "\${${key}}"`).then(
      () => true,
      () => false,
    );
  try {
    await writeFile(
      envFile,
      `${savedEnvironment}\n${Object.entries(providerEnvironment)
        .map(([key, value]) => `${key}=${value}`)
        .join('\n')}\n`,
      { mode: 0o600 },
    );
    await compose('up', '-d', '--no-deps', '--force-recreate', 'server');
    await waitReady(origin, originalToken);
    for (const key of providerKeys) {
      assert.equal(await contains('server', key), true, key);
      assert.equal(await missing('workspace', key), true, key);
      assert.equal(await missing('browser', key), true, key);
    }
  } finally {
    await writeFile(envFile, savedEnvironment, { mode: 0o600 });
    await compose('up', '-d', '--no-deps', '--force-recreate', 'server').catch(() => {});
    await waitReady(origin, originalToken).catch(() => {});
  }
  console.log(
    `${providerKeys.length} provider credential variables reach only the server container.`,
  );

  const runtimeAddress = (
    await command([
      'inspect',
      '--format',
      '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}',
      `${project}-runtime-1`,
    ])
  ).trim();
  assert.match(runtimeAddress, /^\d+\.\d+\.\d+\.\d+$/);
  assert.equal(
    (
      await compose(
        'exec',
        '-T',
        'server',
        'curl',
        '-s',
        '-o',
        '/dev/null',
        '-w',
        '%{http_code}',
        'http://runtime:2375/_ping',
      )
    ).trim(),
    '200',
  );
  assert.equal(
    (
      await compose(
        'exec',
        '-T',
        'server',
        'curl',
        '-s',
        '-o',
        '/dev/null',
        '-w',
        '%{http_code}',
        'http://runtime:2375/containers/json',
      )
    ).trim(),
    '403',
  );

  const scripts = `nod-scripts-${project}`;
  const scriptSource = await readFile(
    join(directory, bundle ? '.' : '../../nod-rs/src/runtime', 'browser_run_sandbox.js'),
    'utf8',
  );
  const fromServer = [
    'compose',
    '--project-directory',
    directory,
    '--file',
    join(directory, 'compose.yaml'),
    '--env-file',
    envFile,
    'exec',
    '-T',
    'server',
    'docker',
    'exec',
    '-i',
    '-u',
    '65534:65534',
    scripts,
  ];
  const answer = await new Promise((resolve, reject) => {
    const child = spawn(
      'docker',
      [
        ...fromServer,
        'node',
        '--disable-sigusr1',
        '--permission',
        '--disallow-code-generation-from-strings',
        '--max-old-space-size=64',
        '-e',
        scriptSource,
      ],
      { cwd: directory, env: environment, stdio: ['pipe', 'pipe', 'inherit'] },
    );
    let output = '';
    child.stdout.on('data', (chunk) => {
      output += chunk;
      if (output.includes('\n')) child.stdin.end();
    });
    child.on('error', reject);
    child.on('exit', () => resolve(output));
    child.stdin.write(`${JSON.stringify({ type: 'start', code: 'return 40 + 2;' })}\n`);
  });
  assert.equal(JSON.parse(answer).result, '42', answer);
  await assert.rejects(command([...fromServer, 'true']));
  assert.equal((await command(['exec', scripts, 'ls', '/sys/class/net'])).trim(), 'lo');
  await assert.rejects(command(['exec', scripts, 'sh', '-c', 'echo probe > /tmp/probe']));
  console.log('The script container runs only the fixed command, with no network or writes.');

  const isolated =
    'test ! -S /var/run/docker.sock && test -z "$NOD_AUTH_TOKEN" && test -z "$NOD_VAULT_KEY" && test ! -e /app/.env';
  await compose('exec', '-T', 'workspace', 'sh', '-c', isolated);
  await compose('exec', '-T', 'browser', 'sh', '-c', isolated);
  const networkScript = `node -e 'const s=require("node:net").connect({host:"${runtimeAddress}",port:2375});s.on("connect",()=>process.exit(1));s.on("error",()=>process.exit(0));setTimeout(()=>process.exit(0),1500)'`;
  await compose('exec', '-T', 'workspace', 'sh', '-c', networkScript);
  await compose('exec', '-T', 'browser', 'sh', '-c', networkScript);
  await assert.rejects(compose('exec', '-T', 'server', 'sh', '-c', 'touch /app/nod-write-probe'));
  await compose('exec', '-T', 'server', 'sh', '-c', 'test -d /var/lib/nod');
  await compose(
    'exec',
    '-T',
    'postgres',
    'psql',
    '--username',
    'nod',
    '--dbname',
    'nod',
    '--tuples-only',
    '--command',
    'select 1',
  );
  console.log(
    'Workspace isolation, server read-only root, private runtime network, and PostgreSQL storage passed.',
  );

  const id = randomUUID();
  await compose(
    'exec',
    '-T',
    'workspace',
    'sh',
    '-c',
    `mkdir -p /workspace/${id} && printf synthetic-persistence > /workspace/${id}/probe.txt && test ! -S /var/run/docker.sock && test -z "$NOD_AUTH_TOKEN" && test -z "$NOD_VAULT_KEY"`,
  );
  assert.equal(
    (
      await compose(
        'exec',
        '-T',
        'server',
        'sh',
        '-c',
        `cat /var/lib/nod/workspaces/${id}/probe.txt`,
      )
    ).trim(),
    'synthetic-persistence',
  );
  await compose(
    'exec',
    '-T',
    'server',
    'sh',
    '-c',
    'printf synthetic-persistence > /var/lib/nod/hosting-probe',
  );

  const browser = (path, init = {}) =>
    api(origin, originalToken, path, {
      ...init,
      headers: { origin, ...(init.headers ?? {}) },
    });
  const openResponse = await browser('/api/browser/action', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ threadId: id, action: 'open', url: 'https://example.com/' }),
  });
  assert.equal(openResponse.status, 200, await openResponse.clone().text());

  const approve = async (path, init) => {
    const refused = await browser(path, init);
    assert.equal(refused.status, 403, await refused.clone().text());
    const card = await refused.json();
    assert.equal(card.status, 'approval_required');
    assert.ok(card.approvalId, 'A mutating browser step should ask for an approval.');
    const decision = await browser(
      `/api/approvals/${encodeURIComponent(card.approvalId)}/decision`,
      {
        method: 'POST',
        headers: { 'content-type': 'application/json' },
        body: JSON.stringify({ decision: 'allow' }),
      },
    );
    assert.equal(decision.status, 200, await decision.clone().text());
    const outcome = await decision.json();
    assert.equal(outcome.status, 'done', JSON.stringify(outcome));
  };

  const marker = `nod-browser-${id}`;
  await approve('/api/browser/action', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({
      threadId: id,
      action: 'evaluate',
      script: `(() => { const heading=document.createElement('h1'); heading.textContent=${JSON.stringify(marker)}; const button=document.createElement('button'); button.textContent='Complete synthetic check'; button.onclick=() => { heading.textContent+=' complete'; }; document.body.replaceChildren(heading,button); })()`,
    }),
  });
  const snapshot = await browser('/api/browser/action', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ threadId: id, action: 'snapshot' }),
  });
  assert.equal(snapshot.status, 200);
  assert.ok((await snapshot.text()).includes(marker));
  await approve('/api/browser/action', {
    method: 'POST',
    headers: { 'content-type': 'application/json' },
    body: JSON.stringify({ threadId: id, action: 'click', selector: 'button' }),
  });
  assert.ok(
    (
      await (
        await browser('/api/browser/action', {
          method: 'POST',
          headers: { 'content-type': 'application/json' },
          body: JSON.stringify({ threadId: id, action: 'snapshot' }),
        })
      ).text()
    ).includes(`${marker} complete`),
  );
  const screen = await browser(`/api/browser/screen?threadId=${encodeURIComponent(id)}`);
  assert.equal(screen.status, 200);
  const image = Buffer.from(await screen.arrayBuffer());
  assert.ok(image.length > 1000);
  assert.equal(image.subarray(0, 8).toString('hex'), '89504e470d0a1a0a');
  assert.equal(image.subarray(12, 16).toString(), 'IHDR');
  assert.ok(image.readUInt32BE(16) > 0 && image.readUInt32BE(20) > 0);
  console.log(`Chromium opened a public page and captured a PNG (${image.length} bytes).`);

  await compose('up', '-d', '--no-deps', '--force-recreate', 'server');
  await waitReady(origin, originalToken);
  assert.equal(
    (await compose('exec', '-T', 'server', 'sh', '-c', 'cat /var/lib/nod/hosting-probe')).trim(),
    'synthetic-persistence',
  );

  const firstServer = (await compose('ps', '--quiet', 'server')).trim();
  const secondPort = await freePort();
  const secondProject = `nod-check-${randomUUID()}`;
  const secondEnv = join(scratch, 'second.env');
  const secondOrigin = `http://localhost:${secondPort}`;
  await writeEnvironment(secondEnv, originalToken, secondProject, secondPort, vault);
  try {
    environment.COMPOSE_PROJECT_NAME = secondProject;
    if (bundle) delete environment.NOD_ENV_FILE;
    else environment.NOD_ENV_FILE = secondEnv;
    environment.PORT = String(secondPort);
    environment.NOD_PUBLIC_URL = secondOrigin;
    installations.push({
      directory,
      envFile: bundle ? join(directory, '.env') : secondEnv,
      project: secondProject,
    });
    await compose('up', '-d', '--no-build', '--wait', '--wait-timeout', '240');
    await waitReady(secondOrigin, originalToken);
    await assert.rejects(
      compose('exec', '-T', 'server', 'sh', '-c', 'test -e /var/lib/nod/hosting-probe'),
    );
    await compose('down', '--volumes', '--remove-orphans').catch(() => {});
  } finally {
    environment.COMPOSE_PROJECT_NAME = project;
    environment.NOD_ENV_FILE = envFile;
    environment.PORT = String(port);
    environment.NOD_PUBLIC_URL = origin;
    if (bundle) delete environment.NOD_ENV_FILE;
  }
  assert.equal((await compose('ps', '--quiet', 'server')).trim(), firstServer);
  console.log('Fresh installations use independent data.');

  const replacement = randomBytes(32).toString('base64url');
  await writeEnvironment(envFile, replacement, project, port, vault);
  await compose('up', '-d', '--no-deps', '--force-recreate', 'server');
  await waitReady(origin, replacement);
  assert.equal((await api(origin, originalToken, '/api/session')).status, 401);
  assert.equal(
    (
      await api(origin, undefined, '/api/session', {
        headers: { cookie: cookie.split(';')[0] },
      })
    ).status,
    401,
  );
  assert.equal((await api(origin, replacement, '/api/session')).status, 200);
  assert.equal(
    (await compose('exec', '-T', 'server', 'sh', '-c', 'cat /var/lib/nod/hosting-probe')).trim(),
    'synthetic-persistence',
  );
  const logs = await compose('logs', '--no-color', 'server', 'runtime');
  for (const secret of [originalToken, replacement, vault]) assert.ok(!logs.includes(secret));
  console.log(
    'Container replacement preserves data; token rotation revokes old Bearer and cookie access without logging secrets.',
  );

  if (bundle) {
    const backup = join(scratch, 'backup');
    await shell('backup.sh', backup);
    assert.equal(
      await readFile(join(backup, 'source-commit'), 'utf8'),
      await readFile(join(directory, 'source-revision'), 'utf8'),
    );
    await compose('down');
    directory = join(scratch, 'restored');
    envFile = join(directory, '.env');
    const restoredProject = `${project}-restored`;
    installations.push({ directory, envFile, project: restoredProject });
    await cp(bundle, directory, { recursive: true, mode: constants.COPYFILE_FICLONE });
    environment.COMPOSE_PROJECT_NAME = restoredProject;
    if (!bundle) environment.NOD_ENV_FILE = envFile;
    environment.PORT = String(port);
    environment.NOD_PUBLIC_URL = origin;
    await shell('restore.sh', backup, restoredProject);
    await shell('install.sh');
    await waitReady(origin, replacement);
    assert.equal(
      (await compose('exec', '-T', 'server', 'sh', '-c', 'cat /var/lib/nod/hosting-probe')).trim(),
      'synthetic-persistence',
    );
    assert.equal(
      (
        await compose(
          'exec',
          '-T',
          'server',
          'sh',
          '-c',
          `cat /var/lib/nod/workspaces/${id}/probe.txt`,
        )
      ).trim(),
      'synthetic-persistence',
    );
    console.log(
      'Standalone bundle backup and fresh-project restore preserve authentication, workspace, server state, and PostgreSQL.',
    );
  }
} finally {
  for (const installation of installations) {
    await command([
      'compose',
      '--project-directory',
      installation.directory,
      '--file',
      join(installation.directory, 'compose.yaml'),
      '--env-file',
      installation.envFile,
      '--project-name',
      installation.project,
      'down',
      '--volumes',
      '--remove-orphans',
    ]).catch(() => {});
  }
  await rm(scratch, { recursive: true, force: true });
}
