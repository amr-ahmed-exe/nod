import { mkdtempSync, mkdirSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { describe, expect, it } from 'vitest';
import { assembleRustWeb, verifyRustWeb } from './assemble-rust-web.mjs';

function makeFixtureRoot() {
  const root = mkdtempSync(join(tmpdir(), 'nod-assemble-test-'));
  const webDist = join(root, 'dist', 'web');
  const desktopDist = join(root, 'dist', 'desktop-ui');
  const targetDir = join(root, 'nod-rs', 'web');
  mkdirSync(webDist, { recursive: true });
  mkdirSync(desktopDist, { recursive: true });
  writeFileSync(join(webDist, 'index.html'), '<!doctype html><html><body>app</body></html>');
  writeFileSync(join(webDist, 'theme-init.js'), 'window.__theme = "dark";');
  mkdirSync(join(webDist, 'src', 'web'), { recursive: true });
  writeFileSync(
    join(webDist, 'src', 'web', 'access.html'),
    '<!doctype html><html><body>access</body></html>',
  );
  writeFileSync(
    join(webDist, 'src', 'web', 'chat.html'),
    '<!doctype html><html><body>chat</body></html>',
  );
  writeFileSync(join(desktopDist, 'index.html'), '<!doctype html><html><body>setup</body></html>');
  writeFileSync(join(desktopDist, 'setup.js'), 'console.log("setup");');
  writeFileSync(join(desktopDist, 'setup.css'), 'body {}');
  writeFileSync(join(desktopDist, 'styles.css'), 'html {}');
  writeFileSync(join(desktopDist, 'Geist-Variable.woff2'), 'font-bytes');
  return { root, webDist, desktopDist, targetDir };
}

describe('assemble-rust-web', () => {
  it('assembles and verifies manifest hashes, and rejects tampering or unlisted assets', () => {
    const fixture = makeFixtureRoot();
    try {
      const manifest = assembleRustWeb({ root: fixture.root });
      expect(manifest.version).toBe(1);
      expect(manifest.files.length).toBeGreaterThanOrEqual(7);
      expect(verifyRustWeb({ root: fixture.root }).files).toEqual(manifest.files);

      writeFileSync(join(fixture.targetDir, 'index.html'), 'tampered');
      expect(() => verifyRustWeb({ root: fixture.root })).toThrow(/Manifest hash mismatch/);

      assembleRustWeb({ root: fixture.root });
      writeFileSync(join(fixture.targetDir, 'extra.txt'), 'unlisted');
      expect(() => verifyRustWeb({ root: fixture.root })).toThrow(/Unlisted asset/);

      assembleRustWeb({ root: fixture.root });
      writeFileSync(join(fixture.webDist, 'index.html'), '<!doctype html><html>updated</html>');
      expect(() => verifyRustWeb({ root: fixture.root })).toThrow(/stale compared/);
    } finally {
      rmSync(fixture.root, { recursive: true, force: true });
    }
  });

  it('rejects missing required assets and unsafe target paths', () => {
    const fixture = makeFixtureRoot();
    try {
      rmSync(join(fixture.webDist, 'theme-init.js'));
      expect(() => assembleRustWeb({ root: fixture.root })).toThrow(/Missing required web asset/);
      expect(() =>
        assembleRustWeb({
          root: fixture.root,
          targetDir: join(fixture.root, 'elsewhere'),
        }),
      ).toThrow(/unexpected target directory/);
    } finally {
      rmSync(fixture.root, { recursive: true, force: true });
    }
  });
});
