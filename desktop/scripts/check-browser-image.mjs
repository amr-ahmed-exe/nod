import assert from 'node:assert/strict';
import { execFile } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { mkdtemp, rm } from 'node:fs/promises';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { setTimeout as delay } from 'node:timers/promises';
import { promisify } from 'node:util';
import { createContainerBrowserComputer } from '../../src/providers/container-browser/index.ts';

const execute = promisify(execFile);
const image = process.env.NOD_BROWSER_IMAGE || process.argv[2] || 'nod-desktop-browser:experiment';

async function docker(args, timeout = 30000) {
  const result = await execute('docker', args, { timeout, maxBuffer: 64 * 1024 });
  return result.stdout.trim();
}

if (process.argv.includes('--build')) {
  await docker(
    ['build', '--platform', 'linux/amd64', '-f', 'Dockerfile.browser', '-t', image, '.'],
    30 * 60_000,
  );
}

const name = 'nod-browser-check-' + randomUUID();
const dataRoot = await mkdtemp(join(tmpdir(), 'nod-browser-check-'));
const computer = createContainerBrowserComputer({ dataRoot, container: name });

try {
  await docker([
    'run',
    '-d',
    '--name',
    name,
    '--label',
    'dev.nod.desktop.disposable=true',
    '--init',
    '--cap-drop',
    'ALL',
    '--security-opt',
    'no-new-privileges:true',
    '--read-only',
    '--pids-limit',
    '768',
    '--shm-size',
    '256m',
    '--memory',
    '2g',
    '--cpus',
    '2',
    '--tmpfs',
    '/tmp:size=1g',
    '--tmpfs',
    '/home/node:uid=1000,gid=1000,mode=700,size=256m',
    '--tmpfs',
    '/data:uid=1000,gid=1000,mode=700,size=256m',
    image,
  ]);

  let ready = false;
  for (let attempt = 0; attempt < 90; attempt += 1) {
    if ((await docker(['inspect', '--format', '{{.State.Running}}', name])) !== 'true') {
      throw new Error('The built browser worker exited before its control socket was ready.');
    }
    try {
      await docker([
        'exec',
        name,
        'node',
        '-e',
        'const s=require("node:net").connect("/data/control.sock");s.on("connect",()=>{s.end();process.exit(0)});s.on("error",()=>process.exit(1))',
      ]);
      ready = true;
      break;
    } catch {}
    await delay(500);
  }
  assert.ok(ready, 'The built browser control socket did not become ready.');

  const release = await docker(['exec', name, 'cat', '/etc/alpine-release']);
  assert.match(release, /^3\.2\d\./, 'The browser image must run Alpine 3.2x.');

  const report = JSON.parse(
    await docker([
      'exec',
      name,
      'node',
      '-e',
      'process.report.excludeNetwork=true;process.stdout.write(JSON.stringify({glibc:process.report.getReport().header.glibcVersionRuntime||null,arch:process.arch}))',
    ]),
  );
  assert.equal(report.glibc, null, 'The browser image must run on musl, not glibc.');
  assert.match(report.arch, /^(x64|arm64)$/);

  const native = await docker([
    'exec',
    name,
    'sh',
    '-c',
    'ls -1 /app/node_modules/agent-browser/bin/agent-browser-linux-musl-* | head -n 1',
  ]);
  assert.match(native, /agent-browser-linux-musl-(x64|arm64)$/);
  assert.match(await docker(['exec', name, native, '--version']), /\d+\.\d+\.\d+/);

  const chromiumBin = await docker(['exec', name, 'sh', '-c', 'command -v chromium']);
  assert.match(chromiumBin, /\/chromium$/);
  await docker(['exec', name, '/app/src/providers/container-browser/chromium.sh', '--version']);
  assert.ok(
    await docker(['exec', name, 'fc-list', ':lang=ar', 'family']),
    'The browser image must have a font for Arabic text.',
  );
  const xvfbBin = await docker(['exec', name, 'sh', '-c', 'command -v Xvfb']);
  assert.match(xvfbBin, /\/Xvfb$/);
  await docker(['exec', name, 'sh', '-c', 'Xvfb -help 2>&1 | head -n 1 || true']);

  await docker([
    'exec',
    name,
    'node',
    '-e',
    'const fs=require("node:fs");for(const p of ["/Users","/opt/nod-assets","/var/run/docker.sock"])if(fs.existsSync(p))process.exit(1);if(Object.keys(process.env).some(k=>!["PATH","HOSTNAME","HOME","NODE_VERSION","YARN_VERSION"].includes(k)))process.exit(1)',
  ]);

  const thread = randomUUID();
  const result = await computer.act(thread, { action: 'open', url: 'https://example.com' });
  assert.equal(new URL(result.url).origin, 'https://example.com');
  assert.ok((await computer.screenshot(thread)).length > 100);

  console.log(
    'Alpine 3.21, musl agent-browser, Chromium, Xvfb, public navigation, screenshot and credential/mount boundaries passed.',
  );
} finally {
  await computer.dispose().catch(() => {});
  await docker(['rm', '--force', name]).catch(() => {});
  await rm(dataRoot, { recursive: true, force: true });
}
