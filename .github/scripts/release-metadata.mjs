import { statSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { fail, sha256File, writeJson } from './release-lib.mjs';

const WINDOWS = 'win32-x64';
const LINUX = 'linux-x64';

function releaseUrl(plan, name) {
  return 'https://github.com/' + plan.repository + '/releases/download/' + plan.tag + '/' + name;
}

function fileEntry(file) {
  return { file: file.name, bytes: file.bytes, sha256: file.sha256 };
}

function sumsFor(stageDir, names) {
  return (
    names
      .slice()
      .sort((a, b) => a.localeCompare(b))
      .map((name) => sha256File(join(stageDir, name)) + '  ' + name)
      .join('\n') + '\n'
  );
}

export function writeMetadata(stageDir, plan, windows, linux, root) {
  const winRelease = {
    version: plan.version,
    source: plan.source,
    platform: WINDOWS,
    signing: windows.signing,
    installer: fileEntry(windows.installer),
    runtime: windows.runtime,
    files: windows.files,
  };
  const linuxRelease = {
    version: plan.version,
    source: plan.source,
    platform: LINUX,
    app: fileEntry(linux.app),
    archive: fileEntry(linux.archive),
    package: fileEntry(linux.package),
    headless: fileEntry(linux.headless),
    headlessArchive: fileEntry(linux.headlessArchive),
    files: linux.files,
  };
  writeJson(join(stageDir, 'release.json'), winRelease);
  writeJson(join(stageDir, 'release-win32-x64.json'), winRelease);
  writeJson(join(stageDir, 'release-linux-x64.json'), linuxRelease);
  writeJson(join(stageDir, 'update.json'), {
    url: releaseUrl(plan, 'nod-Setup-x64.exe'),
    name: 'Nod ' + plan.version,
    pub_date: plan.builtAt,
    version: plan.version,
    platform: WINDOWS,
    sha256: windows.installer.sha256,
    size: windows.installer.bytes,
  });
  writeJson(join(stageDir, 'update-win32-x64.json'), {
    url: releaseUrl(plan, 'nod-Setup-x64.exe'),
    name: 'Nod ' + plan.version,
    pub_date: plan.builtAt,
    version: plan.version,
    platform: WINDOWS,
    sha256: windows.installer.sha256,
    size: windows.installer.bytes,
    installer: windows.installer.name,
    runtime: windows.runtime.file,
    runtimeSha256: windows.runtime.sha256,
    runtimeBytes: windows.runtime.bytes,
  });
  const names = [
    ...windows.files.map((file) => file.name),
    ...linux.files.map((file) => file.name),
    'release.json',
    'release-win32-x64.json',
    'release-linux-x64.json',
    'update.json',
    'update-win32-x64.json',
  ];
  writeFileSync(join(stageDir, 'SHA256SUMS'), sumsFor(stageDir, names));
  writeFileSync(join(stageDir, 'SHA256SUMS.txt'), sumsFor(stageDir, names));
  writeFileSync(
    join(stageDir, 'SHA256SUMS-linux-x64'),
    sumsFor(
      stageDir,
      linux.files.map((file) => file.name),
    ),
  );
  writeFileSync(join(root, '.local', 'release-SHA256SUMS'), sumsFor(stageDir, names));
  const files = names.map((name) => {
    const path = join(stageDir, name);
    return { name, bytes: statSync(path).size, sha256: sha256File(path) };
  });
  writeJson(join(root, '.local', 'release-files.json'), files);
  const assets = [...names, 'SHA256SUMS', 'SHA256SUMS.txt', 'SHA256SUMS-linux-x64'].sort();
  if (assets.length > 30)
    fail('The release has ' + assets.length + ' assets; GitHub allows at most 30.');
  return { assets, files };
}

export function writeNotes(root, plan, files) {
  const names = new Set(files.map((file) => file.name));
  const downloads = [];
  if (names.has('nod-Setup-x64.exe'))
    downloads.push('- [Windows x64](' + releaseUrl(plan, 'nod-Setup-x64.exe') + ')');
  if (names.has('nod-windows-x86_64.zip'))
    downloads.push(
      '- [Windows x64 portable ZIP](' + releaseUrl(plan, 'nod-windows-x86_64.zip') + ')',
    );
  if (names.has('nod-linux-x86_64.tar.gz'))
    downloads.push('- [Linux x64](' + releaseUrl(plan, 'nod-linux-x86_64.tar.gz') + ')');
  if (names.has('nod-linux-x86_64.deb'))
    downloads.push('- [Debian and Ubuntu x64](' + releaseUrl(plan, 'nod-linux-x86_64.deb') + ')');
  if (names.has('nod-linux-x86_64-headless.tar.gz'))
    downloads.push(
      '- [Linux x64 server, no GUI](' + releaseUrl(plan, 'nod-linux-x86_64-headless.tar.gz') + ')',
    );
  const runtime = files.find((file) => file.name === 'nod-Runtime-win32-x64.tar.gz');
  const descriptor = files.find((file) => file.name.indexOf('runtime-win32-x64-') === 0);
  if (runtime)
    downloads.push(
      '- [Windows private computer runtime](' +
        releaseUrl(plan, 'nod-Runtime-win32-x64.tar.gz') +
        ')',
    );
  if (descriptor)
    downloads.push('- [Windows runtime descriptor](' + releaseUrl(plan, descriptor.name) + ')');
  const lines = [];
  lines.push('# Nod ' + plan.version);
  lines.push('');
  if (plan.video) {
    lines.push('[Watch the release video](' + plan.video.url + ')');
    lines.push('');
  }
  lines.push(plan.highlights.trimEnd());
  lines.push('');
  lines.push('## Downloads');
  lines.push('');
  lines.push(...downloads);
  lines.push('');
  lines.push(
    'The Windows installer downloads its private computer runtime on first setup. The runtime files above are for offline installs.',
  );
  lines.push('');
  lines.push(
    'The Linux build is a preview. Local setup needs the Linux runtime port. Until then, connect Nod to a server.',
  );
  lines.push('');
  lines.push('## Install');
  lines.push('');
  lines.push('Windows: run `nod-Setup-x64.exe`, then open Nod.');
  lines.push('');
  lines.push(
    'Linux: `tar -xzf nod-linux-x86_64.tar.gz`, then run `./nod`. On Debian or Ubuntu, install `nod-linux-x86_64.deb` instead.',
  );
  lines.push('');
  lines.push('## Verify');
  lines.push('');
  lines.push('```sh');
  lines.push('sha256sum --check SHA256SUMS');
  lines.push('```');
  lines.push('');
  lines.push('## Build details');
  lines.push('');
  lines.push('- Version: `' + plan.version + '`');
  lines.push('- Source: `' + plan.source + '`');
  lines.push('- Previous release: `' + plan.previousTag + '`');
  lines.push('- Signing: `' + plan.signingMode + '`');
  if (runtime) lines.push('- Runtime: `' + runtime.sha256 + '`');
  lines.push('');
  lines.push(
    'Built from the Nod repository with the Rust desktop host. The UI is the same web app; Electron is not included.',
  );
  lines.push('');
  writeFileSync(join(root, '.local', 'nod-release-notes.md'), lines.join('\n') + '\n');
  return join(root, '.local', 'nod-release-notes.md');
}
