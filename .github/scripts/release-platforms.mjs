import { statSync } from 'node:fs';
import { join } from 'node:path';
import { copyAsset, namedFiles, required } from './release-assets.mjs';
import { fail, fileInfo, readJson, run, sha256File, writeJson } from './release-lib.mjs';

const WINDOWS = 'win32-x64';
export const ANDROID_APP = 'nod-android-arm64.apk';

function descriptorPath(runtime, archive) {
  const entries = [...runtime.entries()]
    .filter(([name]) => /^runtime-win32-x64(-[a-f0-9]{12})?\.json$/.test(name))
    .sort((left, right) => right[0].length - left[0].length);
  if (entries.length === 0) fail('The Windows runtime descriptor is missing.');
  const descriptor = readJson(entries[0][1]);
  if (!descriptor || typeof descriptor !== 'object')
    fail('The Windows runtime descriptor is not an object.');
  if (descriptor.version !== 1) fail('The Windows runtime descriptor version is not 1.');
  if (descriptor.platform !== WINDOWS)
    fail('The Windows runtime descriptor platform is not ' + WINDOWS + '.');
  if (
    typeof descriptor.fingerprint !== 'string' ||
    !/^[a-f0-9]{12,64}$/.test(descriptor.fingerprint)
  ) {
    fail('The Windows runtime descriptor fingerprint is invalid.');
  }
  if (!descriptor.guest || typeof descriptor.guest !== 'object')
    fail('The Windows runtime guest metadata is missing.');
  if (descriptor.guest.sha256 !== sha256File(archive)) {
    fail('The Windows runtime archive does not match its descriptor hash.');
  }
  if (descriptor.guest.bytes !== statSync(archive).size) {
    fail('The Windows runtime archive does not match its descriptor size.');
  }
  return { descriptor, name: 'runtime-win32-x64-' + descriptor.fingerprint + '.json' };
}

export function stageWindows(sourceDir, runtimeDir, destination, plan) {
  const windows = namedFiles(sourceDir);
  const runtime = namedFiles(runtimeDir);
  const files = [];
  const put = (source, name) => {
    const info = copyAsset(source, destination, name);
    files.push(info);
    return info;
  };
  put(required(windows, 'nod-Setup-x64.exe', 'Windows installer'), 'nod-Setup-x64.exe');
  put(required(windows, 'nod-windows-x86_64.exe', 'Windows app'), 'nod-windows-x86_64.exe');
  put(required(windows, 'nod-windows-x86_64.zip', 'Windows archive'), 'nod-windows-x86_64.zip');
  put(required(windows, 'nod-install.ps1', 'PowerShell installer'), 'nod-install.ps1');
  const certificate = windows.get('signing.cer');
  if (certificate) put(certificate, 'signing.cer');
  const runtimeArchive = required(
    runtime,
    'nod-Runtime-win32-x64.tar.gz',
    'Windows runtime archive',
  );
  put(runtimeArchive, 'nod-Runtime-win32-x64.tar.gz');
  const selected = descriptorPath(runtime, runtimeArchive);
  writeJson(join(destination, selected.name), selected.descriptor);
  writeJson(join(destination, 'runtime-win32-x64.json'), selected.descriptor);
  files.push(fileInfo(destination, join(destination, selected.name)));
  files.push(fileInfo(destination, join(destination, 'runtime-win32-x64.json')));
  const find = (name) => {
    const entry = files.find((file) => file.name === name);
    if (!entry) fail(name + ' was not staged.');
    return entry;
  };
  const runtimeFile = find('nod-Runtime-win32-x64.tar.gz');
  return {
    installer: find('nod-Setup-x64.exe'),
    app: find('nod-windows-x86_64.exe'),
    archive: find('nod-windows-x86_64.zip'),
    signing: certificate ? { mode: plan.signingMode, file: 'signing.cer' } : { mode: 'unsigned' },
    runtime: {
      file: runtimeFile.name,
      bytes: runtimeFile.bytes,
      sha256: runtimeFile.sha256,
      fingerprint: selected.descriptor.fingerprint,
      descriptor: selected.name,
    },
    files,
  };
}

export function stageAndroid(sourceDir, destination) {
  const app = required(namedFiles(sourceDir), ANDROID_APP, 'Android app');
  return copyAsset(app, destination, ANDROID_APP);
}

export function stageLinux(sourceDir, destination) {
  const linux = namedFiles(sourceDir);
  const files = [];
  const put = (source, name) => {
    const info = copyAsset(source, destination, name);
    files.push(info);
    return info;
  };
  put(required(linux, 'nod-linux-x86_64', 'Linux app'), 'nod-linux-x86_64');
  put(required(linux, 'nod-linux-x86_64.tar.gz', 'Linux app archive'), 'nod-linux-x86_64.tar.gz');
  put(required(linux, 'nod-linux-x86_64.deb', 'Linux package'), 'nod-linux-x86_64.deb');
  put(
    required(linux, 'nod-linux-x86_64-headless', 'Linux headless app'),
    'nod-linux-x86_64-headless',
  );
  put(
    required(linux, 'nod-linux-x86_64-headless.tar.gz', 'Linux headless archive'),
    'nod-linux-x86_64-headless.tar.gz',
  );
  put(required(linux, 'nod-install.sh', 'Linux installer'), 'nod-install.sh');
  if (process.platform !== 'win32') {
    run('chmod', [
      '0755',
      join(destination, 'nod-linux-x86_64'),
      join(destination, 'nod-linux-x86_64-headless'),
      join(destination, 'nod-install.sh'),
    ]);
  }
  const find = (name) => {
    const entry = files.find((file) => file.name === name);
    if (!entry) fail(name + ' was not staged.');
    return entry;
  };
  return {
    app: find('nod-linux-x86_64'),
    archive: find('nod-linux-x86_64.tar.gz'),
    package: find('nod-linux-x86_64.deb'),
    headless: find('nod-linux-x86_64-headless'),
    headlessArchive: find('nod-linux-x86_64-headless.tar.gz'),
    installer: find('nod-install.sh'),
    files,
  };
}
