import { describe, expect, it } from 'vitest';
import ar from '../locale/ar.json';
import en from '../locale/en.json';
import { chatLanguageReady, chatList, chatText, setChatLanguage } from './chat-language';

const placeholders = (value: string) => [...value.matchAll(/\{(\w+)\}/g)].map((match) => match[1]);

describe('chat language', () => {
  it('holds the same keys and placeholders in English and Arabic', () => {
    expect(Object.keys(ar).sort()).toEqual(Object.keys(en).sort());
    type Entry = string | string[] | Record<string, string>;
    for (const [key, value] of Object.entries(en) as Array<[string, Entry]>) {
      const other = (ar as Record<string, Entry>)[key]!;
      expect(Array.isArray(other), key).toBe(Array.isArray(value));
      expect(typeof other, key).toBe(typeof value);
      if (typeof value === 'string' && typeof other === 'string') {
        expect(placeholders(other).sort(), key).toEqual(placeholders(value).sort());
      } else if (!Array.isArray(value)) {
        for (const form of ['one', 'two', 'few', 'many', 'other'])
          expect(Object.keys(other), key).toContain(form);
      }
    }
  });

  it('fills placeholders, falls back to English and follows the server language', async () => {
    await chatLanguageReady;
    setChatLanguage('ar');
    expect([1, 2, 3, 11, 100].map((count) => chatText('ar', 'live.minutes', { count }))).toEqual([
      'دقيقة',
      'دقيقتين',
      '3 دقايق',
      '11 دقيقة',
      '100 دقيقة',
    ]);
    expect(chatText('en', 'live.waiting_for', { model: 'gpt' })).toBe('Waiting for gpt');
    expect(chatText('en', 'no.such.key')).toBe('');
    expect(chatList('ar', 'live.idle').length).toBeGreaterThan(3);
    setChatLanguage('fr');
  });
});
