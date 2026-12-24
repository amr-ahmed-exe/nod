import { lstatSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fail, fileInfo, readJson, readPlan, verifyPlan, writeJson } from './release-lib.mjs';
import { stageAndroid, stageLinux, stageWindows } from './release-platforms.mjs';
import {
  UPDATE_SIGNATURE,
  sumsSignatureValid,
  writeMetadata,
  writeNotes,
} from './release-metadata.mjs';

export function stageRelease(root, env = process.env) {
  const plan = readPlan(root, env);
  verifyPlan(root, plan);
  if (plan.releaseNeeded === false) {
    console.log('Release ' + plan.tag + ' is already published.');
    return { published: true, plan, assets: [] };
  }
  const windowsDir = resolve(root, env.NOD_WINDOWS_DIR || 'dist/windows');
  const linuxDir = resolve(root, env.NOD_LINUX_DIR || 'dist/linux');
  const runtimeDir = resolve(root, env.NOD_RUNTIME_DIR || '.local/windows-runtime');
  const androidDir = resolve(root, env.NOD_ANDROID_DIR || 'dist/android');
  const stageDir = join(root, 'dist', 'desktop');
  rmSync(stageDir, { recursive: true, force: true });
  mkdirSync(stageDir, { recursive: true });
  const windows = stageWindows(windowsDir, runtimeDir, stageDir, plan);
  const linux = stageLinux(linuxDir, stageDir);
  const android = stageAndroid(androidDir, stageDir);
  const metadata = writeMetadata(stageDir, plan, { windows, linux, android }, root, env);
  writeNotes(root, plan, metadata.files);
  const result = {
    published: false,
    plan,
    stageDir,
    assets: metadata.assets,
    windows,
    linux,
    android,
  };
  writeJson(join(root, '.local', 'desktop-release-stage.json'), result);
  console.log('Staged Nod ' + plan.version + ' with ' + metadata.assets.length + ' assets.');
  return result;
}

export function verifyStaged(root, plan) {
  const stageDir = join(root, 'dist', 'desktop');
  const files = readJson(join(root, '.local', 'release-files.json'));
  const sumsPath = join(stageDir, 'SHA256SUMS');
  const sumsText = readFileSync(sumsPath, 'utf8');
  if (readFileSync(join(stageDir, 'SHA256SUMS.txt'), 'utf8') !== sumsText)
    fail('SHA256SUMS.txt does not match SHA256SUMS.');
  if (
    !sumsSignatureValid(
      root,
      readFileSync(sumsPath),
      readFileSync(join(stageDir, UPDATE_SIGNATURE), 'utf8'),
    )
  )
    fail('The update signature does not match SHA256SUMS.');
  const sums = [];
  for (const line of sumsText.split(/\r?\n/)) {
    if (!line.trim()) continue;
    const match = line.match(/^([a-f0-9]{64})  (.+)$/);
    if (!match) fail('The staged checksum line is invalid: ' + line);
    sums.push({ sha256: match[1], name: match[2] });
  }
  const expected = new Map();
  for (const file of files) {
    const absolute = join(stageDir, file.name);
    const info = fileInfo(stageDir, absolute);
    if (info.bytes !== file.bytes || info.sha256 !== file.sha256) {
      fail('Staged asset ' + file.name + ' does not match its recorded size and hash.');
    }
    if (lstatSync(absolute).isSymbolicLink())
      fail('The staged asset ' + file.name + ' is a symlink.');
    expected.set(file.name, file.sha256);
  }
  for (const entry of sums) {
    if (!expected.has(entry.name))
      fail('The checksum file lists an unknown asset ' + entry.name + '.');
    if (expected.get(entry.name) !== entry.sha256)
      fail('The staged checksum for ' + entry.name + ' does not match.');
  }
  if (expected.size !== sums.length) fail('The checksum file does not list every staged asset.');
  const release = readJson(join(stageDir, 'release.json'));
  if (release.version !== plan.version) fail('release.json has the wrong version.');
  if (release.source !== plan.source) fail('release.json has the wrong source commit.');
  if (release.platform !== 'win32-x64') fail('release.json has the wrong platform.');
  return { stageDir, files, sums };
}
