import { createHash } from 'node:crypto';
import {
  cpSync,
  existsSync,
  lstatSync,
  mkdirSync,
  readdirSync,
  readFileSync,
  rmSync,
  writeFileSync,
} from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const defaultRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');

const requiredWebFiles = [
  'index.html',
  'theme-init.js',
  'src/web/access.html',
  'src/web/chat.html',
];
const setupFileMappings = [
  ['index.html', 'setup.html'],
  ['setup.js', 'setup.js'],
  ['setup.css', 'setup.css'],
  ['styles.css', 'styles.css'],
  ['Geist-Variable.woff2', 'Geist-Variable.woff2'],
];

function sha256Hex(buffer) {
  return createHash('sha256').update(buffer).digest('hex');
}

function assertNoSymlink(targetPath) {
  const stat = lstatSync(targetPath);
  if (stat.isSymbolicLink()) {
    throw new Error(`Symbolic link is not allowed in bundle path: ${targetPath}`);
  }
  return stat;
}

function walkFiles(baseDir, currentDir = baseDir) {
  const results = [];
  for (const entry of readdirSync(currentDir, { withFileTypes: true })) {
    const fullPath = join(currentDir, entry.name);
    const stat = assertNoSymlink(fullPath);
    if (entry.isDirectory()) {
      results.push(...walkFiles(baseDir, fullPath));
    } else if (stat.isFile()) {
      const relPath = relative(baseDir, fullPath).replaceAll('\\', '/');
      if (relPath.startsWith('..') || relPath.startsWith('/')) {
        throw new Error(`Bundle path escaped root: ${relPath}`);
      }
      results.push(relPath);
    }
  }
  return results.sort();
}

function assertSafeTarget(root, targetDir) {
  const expected = resolve(root, 'nod-rs', 'web');
  if (resolve(targetDir) !== expected) {
    throw new Error(`Refusing to modify unexpected target directory: ${targetDir}`);
  }
  if (existsSync(targetDir)) {
    assertNoSymlink(targetDir);
  }
}

export function assembleRustWeb(options = {}) {
  const root = resolve(options.root ?? defaultRoot);
  const webDist = resolve(options.webDist ?? join(root, 'dist', 'web'));
  const desktopDist = resolve(options.desktopDist ?? join(root, 'dist', 'desktop-ui'));
  const targetDir = resolve(options.targetDir ?? join(root, 'nod-rs', 'web'));

  if (!options.allowCustomTarget) {
    assertSafeTarget(root, targetDir);
  } else if (existsSync(targetDir)) {
    assertNoSymlink(targetDir);
  }

  if (!existsSync(webDist)) {
    throw new Error(`Missing built web bundle at ${webDist}`);
  }
  if (!existsSync(desktopDist)) {
    throw new Error(`Missing built desktop UI bundle at ${desktopDist}`);
  }

  for (const rel of requiredWebFiles) {
    const full = join(webDist, rel);
    if (!existsSync(full)) {
      throw new Error(`Missing required web asset: ${full}`);
    }
    assertNoSymlink(full);
  }
  for (const [srcName] of setupFileMappings) {
    const full = join(desktopDist, srcName);
    if (!existsSync(full)) {
      throw new Error(`Missing required desktop setup asset: ${full}`);
    }
    assertNoSymlink(full);
  }

  rmSync(targetDir, { recursive: true, force: true });
  mkdirSync(targetDir, { recursive: true });

  for (const relPath of walkFiles(webDist)) {
    const src = join(webDist, relPath);
    const dst = join(targetDir, relPath);
    mkdirSync(dirname(dst), { recursive: true });
    cpSync(src, dst, { dereference: false });
  }

  for (const [srcName, dstName] of setupFileMappings) {
    const src = join(desktopDist, srcName);
    const dst = join(targetDir, dstName);
    cpSync(src, dst, { dereference: false });
  }

  const files = walkFiles(targetDir)
    .filter((relPath) => relPath !== 'manifest.json')
    .map((relPath) => {
      const data = readFileSync(join(targetDir, relPath));
      return {
        path: relPath,
        sha256: sha256Hex(data),
        bytes: data.length,
      };
    });

  const manifest = { version: 1, files };
  writeFileSync(join(targetDir, 'manifest.json'), `${JSON.stringify(manifest, null, 2)}\n`, 'utf8');
  return manifest;
}

export function verifyRustWeb(options = {}) {
  const root = resolve(options.root ?? defaultRoot);
  const webDist = resolve(options.webDist ?? join(root, 'dist', 'web'));
  const desktopDist = resolve(options.desktopDist ?? join(root, 'dist', 'desktop-ui'));
  const targetDir = resolve(options.targetDir ?? join(root, 'nod-rs', 'web'));
  const manifestPath = join(targetDir, 'manifest.json');

  if (!existsSync(targetDir)) {
    throw new Error(`Missing assembled Rust web bundle at ${targetDir}`);
  }
  assertNoSymlink(targetDir);
  if (!existsSync(manifestPath)) {
    throw new Error(`Missing Rust web manifest at ${manifestPath}`);
  }
  assertNoSymlink(manifestPath);

  const manifest = JSON.parse(readFileSync(manifestPath, 'utf8'));
  if (manifest?.version !== 1 || !Array.isArray(manifest.files) || manifest.files.length === 0) {
    throw new Error('Invalid Rust web manifest format.');
  }

  const expectedMap = new Map();
  for (const entry of manifest.files) {
    if (
      !entry ||
      typeof entry.path !== 'string' ||
      !entry.path ||
      entry.path.startsWith('/') ||
      entry.path.includes('..') ||
      typeof entry.sha256 !== 'string' ||
      !/^[0-9a-f]{64}$/.test(entry.sha256) ||
      typeof entry.bytes !== 'number'
    ) {
      throw new Error(`Invalid manifest entry: ${JSON.stringify(entry)}`);
    }
    const full = join(targetDir, entry.path);
    if (!existsSync(full)) {
      throw new Error(`Manifest asset is missing: ${entry.path}`);
    }
    assertNoSymlink(full);
    const data = readFileSync(full);
    if (data.length !== entry.bytes || sha256Hex(data) !== entry.sha256) {
      throw new Error(`Manifest hash mismatch for ${entry.path}`);
    }
    expectedMap.set(entry.path, entry.sha256);
  }

  const actualFiles = walkFiles(targetDir).filter((relPath) => relPath !== 'manifest.json');
  for (const relPath of actualFiles) {
    if (!expectedMap.has(relPath)) {
      throw new Error(`Unlisted asset in Rust web bundle: ${relPath}`);
    }
  }

  if (existsSync(join(webDist, 'index.html'))) {
    const distHash = sha256Hex(readFileSync(join(webDist, 'index.html')));
    if (expectedMap.get('index.html') !== distHash) {
      throw new Error('Assembled Rust web bundle is stale compared to dist/web/index.html.');
    }
  }
  if (existsSync(join(desktopDist, 'index.html'))) {
    const distSetupHash = sha256Hex(readFileSync(join(desktopDist, 'index.html')));
    if (expectedMap.get('setup.html') !== distSetupHash) {
      throw new Error('Assembled Rust web bundle is stale compared to dist/desktop-ui/index.html.');
    }
  }

  return manifest;
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
  if (process.argv.includes('--check')) {
    const manifest = verifyRustWeb();
    console.log(`Verified ${manifest.files.length} assembled Rust web assets.`);
  } else {
    const manifest = assembleRustWeb();
    console.log(`Assembled ${manifest.files.length} Rust web assets with manifest.`);
  }
}
