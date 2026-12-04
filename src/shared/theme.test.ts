import { describe, expect, it } from 'vitest';
import themesConfig from './themes.json';
import {
  accountThemes,
  normalizeThemeName,
  normalizeThemePreference,
  themeLabels,
} from './account';

describe('theme contract', () => {
  it('accepts every shared theme and the legacy alias', () => {
    expect(accountThemes).toEqual(['system', ...themesConfig.themes.map(({ id }) => id)]);
    for (const { id } of themesConfig.themes) {
      expect(normalizeThemeName(id)).toBe(id);
    }
    expect(normalizeThemeName('catppuccin-mocha')).toBe('cmlk');
    expect(normalizeThemeName('sepia')).toBeUndefined();
    expect(normalizeThemePreference('system')).toBe('system');
    expect(themeLabels.cmlk).toBe('Catppuccin Mocha');
    expect(themeLabels['semi-amoled']).toBe('Semi-AMOLED');
  });
});
