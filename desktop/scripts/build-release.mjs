import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import {
  copyFileSync,
  existsSync,
  mkdirSync,
  readFileSync,
  readdirSync,
  rmSync,
  statSync,
  writeFileSync,
} from 'node:fs';
import { basename, dirname, join, resolve } from 'node:path';
import { copyPostgres } from './postgres-binaries.mjs';

const root = resolve(process.env.NOD_REPO_ROOT || process.cwd());

function fail(message) {
  throw new Error(`desktop build: ${message}`);
}

function argsOf(argv) {
  const values = { target: argv[0] };
  for (let index = 1; index < argv.length; index += 1) {
    const arg = argv[index];
    if (!arg.startsWith('--')) fail(`Unexpected argument ${arg}.`);
    const value = argv[index + 1];
    if (value === undefined || value.startsWith('--')) fail(`Missing value for ${arg}.`);
    values[arg.slice(2)] = value;
    index += 1;
  }
  return values;
}

function run(command, args, options = {}) {
  const result = spawnSync(command, args, {
    cwd: options.cwd || root,
    env: { ...process.env, ...(options.env || {}) },
    stdio: options.stdio || 'inherit',
    encoding: 'utf8',
    shell: false,
  });
  if (result.error) fail(`${command} could not run: ${result.error.message}`);
  if (result.status !== 0) {
    const detail = (result.stderr || result.stdout || '').trim();
    fail(`${command} exited with ${result.status}${detail ? `: ${detail}` : ''}`);
  }
  return (result.stdout || '').trim();
}

function sha256(path) {
  return createHash('sha256').update(readFileSync(path)).digest('hex');
}

function assertFile(path, label) {
  if (!existsSync(path) || !statSync(path).isFile() || statSync(path).size === 0) {
    fail(`${label} is missing: ${path}`);
  }
}

function adminVersion(version) {
  const value = version.trim();
  if (!/^\d+\.\d+\.\d+$/.test(value)) fail(`Invalid release version ${value}.`);
  return value;
}

function findTool(candidates, label) {
  for (const candidate of candidates) {
    if (!candidate) continue;
    if (!candidate.includes('\\') && !candidate.includes('/')) return candidate;
    if (existsSync(candidate)) return candidate;
  }
  fail(`${label} was not found.`);
}

function findMakensis() {
  return findTool(
    [
      process.env.NOD_MAKENSIS,
      'C:\\Program Files (x86)\\NSIS\\makensis.exe',
      'C:\\Program Files\\NSIS\\makensis.exe',
      'C:\\Program Files (x86)\\NSIS\\Bin\\makensis.exe',
      'makensis',
    ],
    'NSIS makensis',
  );
}

function findSevenZip() {
  return findTool(
    [
      process.env.NOD_7Z,
      'C:\\Program Files\\7-Zip\\7z.exe',
      'C:\\Program Files (x86)\\7-Zip\\7z.exe',
      '7z',
    ],
    '7-Zip',
  );
}

function findSigntool() {
  if (process.env.NOD_SIGNTOOL) return process.env.NOD_SIGNTOOL;
  const kits = 'C:\\Program Files (x86)\\Windows Kits\\10\\bin';
  if (existsSync(kits)) {
    const versions = readdirSync(kits)
      .filter((name) => /^\d+\.\d+\.\d+\.\d+$/.test(name))
      .sort((a, b) => b.localeCompare(a, undefined, { numeric: true }));
    for (const version of versions) {
      for (const arch of ['x64', 'x86', 'arm64']) {
        const candidate = join(kits, version, arch, 'signtool.exe');
        if (existsSync(candidate)) return candidate;
      }
    }
  }
  return findTool(['signtool'], 'signtool');
}

function signingSecrets() {
  const encoded = process.env.NOD_WINDOWS_PFX_BASE64;
  const password = process.env.NOD_WINDOWS_PFX_PASSWORD;
  if (!encoded || !password) return null;
  const pfx = join(root, '.local', 'windows-signing.pfx');
  mkdirSync(dirname(pfx), { recursive: true });
  writeFileSync(pfx, Buffer.from(encoded, 'base64'));
  return { pfx, password };
}

function signWindows(paths, out) {
  const mode = process.env.NOD_SIGNING_MODE || 'self-signed';
  const secrets = signingSecrets();
  if (!secrets) {
    if (mode === 'developer-id' || mode === 'artifact-signing') {
      fail(`Signing mode ${mode} requires NOD_WINDOWS_PFX_BASE64 and NOD_WINDOWS_PFX_PASSWORD.`);
    }
    console.log(`Windows signing skipped in ${mode} mode.`);
    return null;
  }
  const signtool = findSigntool();
  for (const path of paths) {
    assertFile(path, 'File to sign');
    run(signtool, [
      'sign',
      '/fd',
      'sha256',
      '/f',
      secrets.pfx,
      '/p',
      secrets.password,
      '/tr',
      'http://timestamp.digicert.com',
      '/td',
      'sha256',
      path,
    ]);
    run(signtool, ['verify', '/pa', '/all', path]);
  }
  const cer = join(out, 'signing.cer');
  const script = [
    '$c = [System.Security.Cryptography.X509Certificates.X509Certificate2]::new($env:NOD_SIGN_PFX, $env:NOD_SIGN_PASSWORD, [System.Security.Cryptography.X509Certificates.X509KeyStorageFlags]::EphemeralKeySet)',
    '[System.IO.File]::WriteAllBytes($env:NOD_SIGN_CER, $c.Export([System.Security.Cryptography.X509Certificates.X509ContentType]::Cert))',
  ].join('; ');
  run('powershell.exe', ['-NoProfile', '-NonInteractive', '-Command', script], {
    env: { NOD_SIGN_PFX: secrets.pfx, NOD_SIGN_PASSWORD: secrets.password, NOD_SIGN_CER: cer },
  });
  assertFile(cer, 'Signing certificate');
  return cer;
}

async function buildWindows(options) {
  const version = adminVersion(options.version);
  const out = resolve(options.out || 'dist/windows');
  rmSync(out, { recursive: true, force: true });
  const app = join(out, 'app');
  mkdirSync(app, { recursive: true });
  run('cargo', ['build', '--manifest-path', 'nod-rs/Cargo.toml', '--release'], {
    env: { NOD_DESKTOP_VERSION: version },
  });
  const binary = join(root, 'nod-rs', 'target', 'release', 'nod.exe');
  assertFile(binary, 'Windows binary');
  copyFileSync(binary, join(app, 'nod.exe'));
  for (const name of ['README.md', 'LICENSE', 'NOTICE']) {
    assertFile(join(root, name), name);
    copyFileSync(join(root, name), join(app, name));
  }
  await copyPostgres({ target: app });
  signWindows([join(app, 'nod.exe')], out);
  const appBinary = join(out, 'nod-windows-x86_64.exe');
  copyFileSync(join(app, 'nod.exe'), appBinary);
  const installerScript = join(root, 'deployment', 'n8n', 'install.ps1');
  assertFile(installerScript, 'PowerShell installer');
  copyFileSync(installerScript, join(out, 'nod-install.ps1'));
  const sevenZip = findSevenZip();
  const zip = join(out, 'nod-windows-x86_64.zip');
  run(
    sevenZip,
    ['a', '-tzip', '-mx=9', zip, 'nod.exe', 'README.md', 'LICENSE', 'NOTICE', 'postgres'],
    {
      cwd: app,
    },
  );
  const makensis = findMakensis();
  const installer = join(out, 'nod-Setup-x64.exe');
  run(makensis, [
    `/DAPP_DIR=${app}`,
    `/DOUTPUT=${installer}`,
    `/DVERSION=${version}`,
    `/DICON=${join(root, 'desktop', 'assets', 'nod.ico')}`,
    join(root, 'desktop', 'scripts', 'windows-installer.nsi'),
  ]);
  assertFile(installer, 'Windows installer');
  signWindows([installer], out);
  rmSync(join(root, '.local', 'windows-signing.pfx'), { force: true });
  rmSync(app, { recursive: true, force: true });
  const files = [installer, appBinary, zip];
  const cer = join(out, 'signing.cer');
  if (existsSync(cer)) files.push(cer);
  return {
    target: 'windows',
    version,
    out,
    files: files.map((path) => ({
      name: basename(path),
      bytes: statSync(path).size,
      sha256: sha256(path),
    })),
  };
}

async function buildLinux(options) {
  const version = adminVersion(options.version);
  const out = resolve(options.out || 'dist/linux');
  rmSync(out, { recursive: true, force: true });
  mkdirSync(out, { recursive: true });
  run('cargo', ['build', '--manifest-path', 'nod-rs/Cargo.toml', '--release'], {
    env: { NOD_DESKTOP_VERSION: version },
  });
  const binary = join(root, 'nod-rs', 'target', 'release', 'nod');
  assertFile(binary, 'Linux binary');
  const app = join(out, 'nod-linux-x86_64');
  copyFileSync(binary, app);
  run('chmod', ['0755', app]);
  const packageDir = join(out, 'package');
  mkdirSync(packageDir, { recursive: true });
  copyFileSync(binary, join(packageDir, 'nod'));
  for (const name of ['README.md', 'LICENSE', 'NOTICE'])
    copyFileSync(join(root, name), join(packageDir, name));
  await copyPostgres({ target: packageDir });
  const tarball = join(out, 'nod-linux-x86_64.tar.gz');
  run('tar', [
    '-czf',
    tarball,
    '-C',
    packageDir,
    'nod',
    'postgres',
    'README.md',
    'LICENSE',
    'NOTICE',
  ]);

  const debRoot = join(out, 'deb');
  mkdirSync(join(debRoot, 'DEBIAN'), { recursive: true });
  mkdirSync(join(debRoot, 'usr', 'bin'), { recursive: true });
  mkdirSync(join(debRoot, 'usr', 'share', 'applications'), { recursive: true });
  mkdirSync(join(debRoot, 'usr', 'share', 'icons', 'hicolor', '256x256', 'apps'), {
    recursive: true,
  });
  mkdirSync(join(debRoot, 'usr', 'share', 'doc', 'nod'), { recursive: true });
  mkdirSync(join(debRoot, 'usr', 'lib', 'nod'), { recursive: true });
  copyFileSync(binary, join(debRoot, 'usr', 'bin', 'nod'));
  run('chmod', ['0755', join(debRoot, 'usr', 'bin', 'nod')]);
  await copyPostgres({ target: join(debRoot, 'usr', 'lib', 'nod') });
  copyFileSync(
    join(root, 'public', 'nod-logo.png'),
    join(debRoot, 'usr', 'share', 'icons', 'hicolor', '256x256', 'apps', 'nod.png'),
  );
  for (const name of ['README.md', 'LICENSE', 'NOTICE'])
    copyFileSync(join(root, name), join(debRoot, 'usr', 'share', 'doc', 'nod', name));
  writeFileSync(
    join(debRoot, 'usr', 'share', 'applications', 'nod.desktop'),
    [
      '[Desktop Entry]',
      'Name=Nod',
      'Comment=Personal AI workspace assistant',
      'Exec=/usr/bin/nod',
      'Icon=nod',
      'Terminal=false',
      'Type=Application',
      'Categories=Utility;Office;Development;',
      '',
    ].join('\n'),
  );
  writeFileSync(
    join(debRoot, 'DEBIAN', 'control'),
    [
      'Package: nod',
      `Version: ${version}`,
      'Section: utils',
      'Priority: optional',
      'Architecture: amd64',
      'Maintainer: amr-ahmed-exe',
      'Depends: libwebkit2gtk-4.1-0, libgtk-3-0',
      'Description: Native Rust desktop assistant with Alpine WSL2/container runtime',
      '',
    ].join('\n'),
  );
  const deb = join(out, 'nod-linux-x86_64.deb');
  run('dpkg-deb', ['--build', '--root-owner-group', debRoot, deb]);

  run(
    'cargo',
    ['build', '--manifest-path', 'nod-rs/Cargo.toml', '--release', '--no-default-features'],
    {
      env: { NOD_DESKTOP_VERSION: version },
    },
  );
  const headlessBinary = join(root, 'nod-rs', 'target', 'release', 'nod');
  assertFile(headlessBinary, 'Linux headless binary');
  const headless = join(out, 'nod-linux-x86_64-headless');
  copyFileSync(headlessBinary, headless);
  run('chmod', ['0755', headless]);
  const headlessDir = join(out, 'headless-package');
  mkdirSync(headlessDir, { recursive: true });
  copyFileSync(headlessBinary, join(headlessDir, 'nod'));
  for (const name of ['README.md', 'LICENSE', 'NOTICE'])
    copyFileSync(join(root, name), join(headlessDir, name));
  const headlessTar = join(out, 'nod-linux-x86_64-headless.tar.gz');
  run('tar', ['-czf', headlessTar, '-C', headlessDir, 'nod', 'README.md', 'LICENSE', 'NOTICE']);
  rmSync(packageDir, { recursive: true, force: true });
  rmSync(debRoot, { recursive: true, force: true });
  rmSync(headlessDir, { recursive: true, force: true });

  const installerScript = join(root, 'deployment', 'n8n', 'install.sh');
  assertFile(installerScript, 'Linux installer');
  const shellInstaller = join(out, 'nod-install.sh');
  copyFileSync(installerScript, shellInstaller);
  run('chmod', ['0755', shellInstaller]);
  const files = [app, tarball, deb, headless, headlessTar, shellInstaller];
  const checksum = join(out, 'SHA256SUMS-linux-x64');
  writeFileSync(
    checksum,
    files.map((path) => `${sha256(path)}  ${basename(path)}`).join('\n') + '\n',
  );
  files.push(checksum);
  return {
    target: 'linux',
    version,
    out,
    files: files.map((path) => ({
      name: basename(path),
      bytes: statSync(path).size,
      sha256: sha256(path),
    })),
  };
}

const args = argsOf(process.argv.slice(2));
const manifest = JSON.parse(readFileSync(join(root, 'desktop', 'release.json'), 'utf8'));
const version = args.version || manifest.version;
const result =
  args.target === 'windows'
    ? await buildWindows({ ...args, version })
    : args.target === 'linux'
      ? await buildLinux({ ...args, version })
      : fail(`Unknown target ${args.target}. Use windows or linux.`);
console.log(JSON.stringify(result, null, 2));
