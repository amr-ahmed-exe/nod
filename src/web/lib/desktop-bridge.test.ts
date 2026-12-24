import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';

const web = readFileSync(new URL('./desktop.ts', import.meta.url), 'utf8');
const rust = readFileSync(new URL('../../../nod-rs/src/main.rs', import.meta.url), 'utf8');

function rustBridgeMethods() {
  const start = rust.indexOf('const bridge = Object.freeze({{');
  const end = rust.indexOf('if (!window.nodDesktop)', start);
  expect(start).toBeGreaterThan(-1);
  expect(end).toBeGreaterThan(start);
  return new Set(
    [...rust.slice(start, end).matchAll(/^ {4}(\w+):/gm)].map((match) => match[1] as string),
  );
}

function declaredMembers() {
  const members: { name: string; optional: boolean; line: number }[] = [];
  const lines = web.split('\n');
  let inside = false;
  lines.forEach((text, line) => {
    if (/^ {2}nodDesktop\?: \{$/.test(text) || /^type DesktopWindowControls = \{$/.test(text))
      inside = true;
    else if (inside && /^( {2})?\};?$/.test(text)) inside = false;
    else if (inside) {
      const match = /^ {2,4}(\w+)(\?)?[(:]/.exec(text);
      if (match && (text.startsWith('    ') || text.startsWith('  '))) {
        members.push({ name: match[1] as string, optional: match[2] === '?', line });
      }
    }
  });
  return members;
}

describe('desktop bridge contract', () => {
  const bridge = rustBridgeMethods();
  const members = declaredMembers();

  it('finds the members the web calls', () => {
    expect(members.length).toBeGreaterThan(20);
    expect(bridge.size).toBeGreaterThan(20);
  });

  it('offers in the Rust bridge every method the web calls without a guard', () => {
    const missing = members.filter((m) => !m.optional && !bridge.has(m.name)).map((m) => m.name);
    expect(missing).toEqual([]);
  });

  it('only calls a method the Rust bridge lacks behind a presence check', () => {
    const lines = web.split('\n');
    const unguarded: string[] = [];
    for (const member of members) {
      if (bridge.has(member.name)) continue;
      lines.forEach((text, line) => {
        if (line === member.line || !new RegExp(`\\b${member.name}\\b`).test(text)) return;
        const guarded =
          text.includes('typeof') ||
          text.startsWith('export function') ||
          text.includes(`${member.name}?.`) ||
          text.includes(`?.${member.name}`);
        if (!guarded) unguarded.push(`${member.name} at line ${line + 1}`);
      });
    }
    expect(unguarded).toEqual([]);
  });

  it('has a text in both languages for every reason the private browser update reports', () => {
    const source = readFileSync(
      new URL('../../../nod-rs/src/runtime/image_update.rs', import.meta.url),
      'utf8',
    );
    const reasons = new Set(
      [...source.matchAll(/(?:known\(|caused\(\s*)"(\w+)"/g)].map((match) => match[1] as string),
    );
    expect(reasons.size).toBeGreaterThan(5);
    for (const language of ['en', 'ar']) {
      const texts = JSON.parse(
        readFileSync(new URL(`../locale/interface/${language}.json`, import.meta.url), 'utf8'),
      ) as Record<string, string>;
      const missing = [...reasons].filter((reason) => !texts[`shell.update_reason_${reason}`]);
      expect(missing).toEqual([]);
    }
  });
});
