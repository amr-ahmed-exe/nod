import { readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath, pathToFileURL } from 'node:url';

const defaultRoot = resolve(dirname(fileURLToPath(import.meta.url)), '..');
const scanTargets = [
  { directory: 'src', extensions: ['.ts', '.tsx', '.css', '.json', '.html'] },
  { directory: 'desktop/ui', extensions: ['.ts', '.tsx', '.css', '.json', '.html'] },
  { directory: 'nod-rs/src', extensions: ['.rs'] },
];
const allowedPaths = new Set([
  'src/web/components/emoji-picker.tsx',
  'src/web/lib/reactions.ts',
  'src/shared/bot-profile.ts',
  'src/web/components/message.tsx',
  'nod-rs/src/api/channels.rs',
]);
const emojiPattern = /\p{Emoji_Presentation}|\p{Extended_Pictographic}\uFE0F/u;

function collectFiles(root, directory, extensions) {
  const files = [];
  const walk = (current) => {
    let entries;
    try {
      entries = readdirSync(current, { withFileTypes: true });
    } catch {
      return;
    }
    for (const entry of entries) {
      const full = join(current, entry.name);
      if (entry.isDirectory()) {
        walk(full);
      } else if (extensions.some((extension) => entry.name.endsWith(extension))) {
        files.push(full);
      }
    }
  };
  walk(join(root, directory));
  return files;
}

export function scanEmojiPolicy(root = defaultRoot) {
  const violations = [];
  for (const target of scanTargets) {
    for (const file of collectFiles(root, target.directory, target.extensions)) {
      const rel = relative(root, file).replaceAll('\\', '/');
      if (allowedPaths.has(rel)) continue;
      const lines = readFileSync(file, 'utf8').split(/\r?\n/);
      lines.forEach((line, index) => {
        if (emojiPattern.test(line)) {
          violations.push({ path: rel, line: index + 1 });
        }
      });
    }
  }
  return violations;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const violations = scanEmojiPolicy();
  if (violations.length > 0) {
    for (const violation of violations.slice(0, 40)) {
      console.error(`${violation.path}:${violation.line}: emoji is not allowed here`);
    }
    console.error(`${violations.length} emoji policy violation(s).`);
    process.exit(1);
  }
  console.log('Emoji policy verified: no emoji outside reactions and channel payloads.');
}
