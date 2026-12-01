import { copyFileSync, mkdirSync, rmSync } from 'node:fs';
import { basename, join } from 'node:path';
import { fail, fileInfo, listFiles } from './release-lib.mjs';

export function namedFiles(directory) {
  const result = new Map();
  for (const path of listFiles(directory)) {
    const name = basename(path);
    if (result.has(name)) fail('Two files are named ' + name + '.');
    result.set(name, path);
  }
  return result;
}

export function required(files, name, label) {
  const path = files.get(name);
  if (!path) fail(label + ' is missing: ' + name + '.');
  return path;
}

export function copyAsset(source, destination, name) {
  if (!/^[A-Za-z0-9._-]+$/.test(name)) fail('Invalid asset name ' + name + '.');
  const target = join(destination, name);
  copyFileSync(source, target);
  const info = fileInfo(destination, target);
  return { name, bytes: info.bytes, sha256: info.sha256 };
}

export function cleanDirectory(path) {
  rmSync(path, { recursive: true, force: true });
  mkdirSync(path, { recursive: true });
}

export function directoryFiles(destination) {
  return listFiles(destination).map((path) => {
    const info = fileInfo(destination, path);
    return { name: info.name, bytes: info.bytes, sha256: info.sha256 };
  });
}
