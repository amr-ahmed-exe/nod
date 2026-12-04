import { readFileSync } from 'node:fs';
import { describe, expect, it } from 'vitest';
import themesConfig from './themes.json';

const css = readFileSync(new URL('../web/theme.css', import.meta.url), 'utf8');
const requiredTokens = [
  '--background',
  '--sidebar',
  '--surface',
  '--surface-overlay',
  '--foreground',
  '--border',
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
});
