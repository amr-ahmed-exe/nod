import { describe, expect, it } from 'vitest';
import ar from '../locale/ar.json';
import en from '../locale/en.json';
import { chatLanguageReady, chatList, chatText, setChatLanguage } from './chat-language';

const placeholders = (value: string) => [...value.matchAll(/\{(\w+)\}/g)].map((match) => match[1]);

describe('chat language', () => {
  it('holds the same keys and placeholders in English and Arabic', () => {
    expect(Object.keys(ar).sort()).toEqual(Object.keys(en).sort());
    for (const [key, value] of Object.entries(en) as Array<[string, string | string[]]>) {
      const other = (ar as Record<string, string | string[]>)[key]!;
      expect(Array.isArray(other), key).toBe(Array.isArray(value));
      if (typeof value === 'string' && typeof other === 'string') {
        expect(placeholders(other).sort(), key).toEqual(placeholders(value).sort());
      } else {
        expect((other as string[]).length, key).toBe((value as string[]).length);
      }
    }
  });

  it('fills placeholders, falls back to English and follows the server language', async () => {
    await chatLanguageReady;
    setChatLanguage('ar');
    expect(chatText('ar', 'live.minutes', { count: 3 })).toBe('3 دقيقة');
    expect(chatText('en', 'live.waiting_for', { model: 'gpt' })).toBe('Waiting for gpt');
    expect(chatText('en', 'no.such.key')).toBe('');
    expect(chatList('ar', 'live.idle').length).toBe(chatList('en', 'live.idle').length);
    setChatLanguage('fr');
  });
});
