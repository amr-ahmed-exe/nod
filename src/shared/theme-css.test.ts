import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import themesConfig from './themes.json';

const css = readFileSync(new URL('../web/theme.css', import.meta.url), 'utf8');
const tones = readFileSync(new URL('../web/tones.css', import.meta.url), 'utf8');
const requiredTokens = [
  '--color-bg-page',
  '--color-bg-sidebar',
  '--color-bg-raised',
  '--color-bg-overlay',
  '--color-text',
  '--color-text-placeholder',
  '--color-base',
  '--ring',
  '--input-background',
  '--selection',
];

describe('theme tokens', () => {
  for (const { id } of themesConfig.themes) {
    it(`defines every required token for ${id}`, () => {
      const block =
        id === 'light'
          ? css.match(/:root\s*\{([\s\S]*?)\n\}/)
          : css.match(new RegExp(`:root\\[data-theme='${id}'\\]\\s*\\{([\\s\\S]*?)\\n\\}`));
      expect(block, `missing theme block for ${id}`).not.toBeNull();
      for (const token of requiredTokens) {
        expect(block?.[1], `${id} is missing ${token}`).toContain(`${token}:`);
      }
    });
  }

  it('applies the dark tone overrides in every dark theme', () => {
    const dark = themesConfig.themes.map(({ id }) => id).filter((id) => id !== 'light');
    const selectors =
      tones.match(/:root:is\(([^)]*)\)\s*:is\(\.app-shell, \.bot-tone\)\[data-tone[^{]*\{/g) ?? [];
    expect(selectors.length).toBeGreaterThanOrEqual(2);
    for (const selector of selectors)
      for (const id of dark)
        expect(selector, `${id} is missing from a tone override`).toContain(`[data-theme='${id}']`);
  });
});
