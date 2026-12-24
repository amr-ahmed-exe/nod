import { readdirSync, readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { createElement } from 'react';
import { renderToStaticMarkup } from 'react-dom/server';
import Markdown from 'react-markdown';
import remarkGfm from 'remark-gfm';
import { afterEach, describe, expect, it, vi } from 'vitest';
import ar from '../locale/ar.json';
import en from '../locale/en.json';
import interfaceAr from '../locale/interface/ar.json';
import interfaceEn from '../locale/interface/en.json';
import { chatLanguageReady, chatList, chatText, setChatLanguage } from './chat-language';
import { rehypeTextDirection, textDirection } from './markdown';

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
      'دقيقتان',
      '3 دقائق',
      '11 دقيقة',
      '100 دقيقة',
    ]);
    expect(chatText('en', 'live.waiting_for', { model: 'gpt' })).toBe('Waiting for gpt');
    expect(chatText('en', 'no.such.key')).toBe('');
    expect(chatList('ar', 'live.idle').length).toBeGreaterThan(3);
    setChatLanguage('fr');
  });
});

const rendered = (text: string, around?: 'rtl' | 'ltr') =>
  renderToStaticMarkup(
    createElement(Markdown, {
      remarkPlugins: [remarkGfm],
      rehypePlugins: [[rehypeTextDirection, around]],
      children: text,
    }),
  ).replaceAll('\n', '');

describe('message direction', () => {
  afterEach(() => setChatLanguage('en'));

  it('gives a mixed line to Arabic on a tie or a near tie and keeps English left to right', () => {
    setChatLanguage('en');
    expect(textDirection('دفع فاتورة Northwind Office')).toBe('rtl');
    expect(textDirection('Northwind Office دفع الفاتورة')).toBe('rtl');
    expect(textDirection('فاتورة Northwind Office')).toBe('rtl');
    expect(textDirection('Please call سارة tomorrow morning')).toBe('ltr');
    expect(textDirection('Please call سارة tomorrow morning', 'rtl')).toBe('ltr');
    expect(textDirection('Northwind Office فاتورة')).toBe('ltr');
    expect(textDirection('Northwind Office فاتورة', 'rtl')).toBe('rtl');
    expect(textDirection('C:/Users/Sara/quotes.pdf')).toBe('ltr');
    expect(textDirection('https://fernway.example', 'rtl')).toBe('ltr');
    expect(textDirection('فاتورة `npm run build now`')).toBe('rtl');
    expect(textDirection('4')).toBeUndefined();
    expect(textDirection('')).toBeUndefined();
    setChatLanguage('ar');
    expect(textDirection('Northwind Office فاتورة')).toBe('rtl');
    expect(textDirection('Send the quote today')).toBe('ltr');
  });

  it('keeps every bullet on the side of its list', () => {
    expect(
      rendered(
        '- إرسال عرض السعر\n- Northwind Office Ltd فاتورة\n- Send the quote today\n- docs/a.md',
        'rtl',
      ),
    ).toBe(
      '<ul dir="rtl"><li dir="rtl">إرسال عرض السعر</li>' +
        '<li dir="rtl"><bdi dir="ltr">Northwind Office Ltd فاتورة</bdi></li>' +
        '<li dir="rtl"><bdi dir="ltr">Send the quote today</bdi></li>' +
        '<li dir="rtl"><bdi dir="ltr">docs/a.md</bdi></li></ul>',
    );
    expect(rendered('- Send the new quote to Northwind Office today\n- اتصل بسارة', 'rtl')).toBe(
      '<ul dir="rtl"><li dir="rtl"><bdi dir="ltr">Send the new quote to Northwind Office today</bdi></li>' +
        '<li dir="rtl">اتصل بسارة</li></ul>',
    );
    expect(rendered('- Send the quote today\n- Pay the invoice now\n- اتصل بسارة')).toBe(
      '<ul dir="ltr"><li dir="ltr">Send the quote today</li>' +
        '<li dir="ltr">Pay the invoice now</li>' +
        '<li dir="ltr"><bdi dir="rtl">اتصل بسارة</bdi></li></ul>',
    );
    expect(rendered('- Send the quote\n\n- Pay the invoice', 'rtl')).toBe(
      '<ul dir="ltr"><li dir="ltr"><p dir="ltr">Send the quote</p></li>' +
        '<li dir="ltr"><p dir="ltr">Pay the invoice</p></li></ul>',
    );
    expect(rendered('- فاتورة الشهر\n\n- Send the **quote**')).toContain(
      '<li dir="rtl"><p dir="rtl"><bdi dir="ltr">Send the <strong>quote</strong></bdi></p></li>',
    );
    expect(rendered('- اتصل بسارة\n  - Send the quote today')).toBe(
      '<ul dir="rtl"><li dir="rtl">اتصل بسارة<ul dir="ltr">' +
        '<li dir="ltr">Send the quote today</li></ul></li></ul>',
    );
  });
});

type Text = string | Record<string, string>;

const names = (value: Text) =>
  [...new Set(placeholders(Object.values(Object(value)).join(' ') || String(value)))].sort();

function sources(directory: string): string[] {
  return readdirSync(directory, { withFileTypes: true }).flatMap((entry) => {
    const path = `${directory}/${entry.name}`;
    if (entry.isDirectory()) return sources(path);
    return /(?<!\.test)\.tsx?$/.test(entry.name) ? [readFileSync(path, 'utf8')] : [];
  });
}

function firstArgument(source: string, start: number) {
  let depth = 0;
  for (let index = start; index < source.length; index++) {
    const character = source[index]!;
    if ('([{'.includes(character)) depth++;
    else if (')]}'.includes(character)) {
      if (!depth) return source.slice(start, index);
      depth--;
    } else if (character === ',' && !depth) return source.slice(start, index);
  }
  return source.slice(start);
}

async function device(languages: string[], cookie = '') {
  vi.resetModules();
  const page = { cookie, documentElement: { lang: '', dir: '' } };
  vi.stubGlobal('navigator', { languages, language: languages[0] });
  vi.stubGlobal('document', page);
  const module = await import('./chat-language');
  await module.interfaceReady;
  return { ...module, page };
}

describe('interface language', () => {
  afterEach(() => vi.unstubAllGlobals());

  it('holds the same keys, placeholders and plural forms in both languages', () => {
    const english = interfaceEn as Record<string, Text>;
    const arabic = interfaceAr as Record<string, Text>;
    expect(Object.keys(arabic).sort()).toEqual(Object.keys(english).sort());
    for (const [key, value] of Object.entries(english)) {
      const other = arabic[key]!;
      expect(typeof other, key).toBe(typeof value);
      expect(names(other), key).toEqual(names(value));
      if (typeof other === 'object')
        expect(Object.keys(other), key).toEqual(
          expect.arrayContaining(['one', 'two', 'few', 'many', 'other']),
        );
    }
  });

  it('has every key the code asks for', () => {
    const keys = Object.keys(interfaceEn);
    const missing = new Set<string>();
    let asked = 0;
    for (const source of sources(fileURLToPath(new URL('../..', import.meta.url)))) {
      for (const call of source.matchAll(/\buiText\(/g)) {
        const argument = firstArgument(source, call.index + call[0].length);
        for (const [, key] of argument.matchAll(/'([a-z]+\.[a-z0-9_]+)'/g)) {
          asked++;
          if (!keys.includes(key!)) missing.add(key!);
        }
        for (const [, prefix] of argument.matchAll(/`([a-z]+\.[a-z0-9_]*)\$\{/g))
          if (!keys.some((key) => key.startsWith(prefix!))) missing.add(`${prefix}*`);
      }
    }
    expect([...missing]).toEqual([]);
    expect(asked).toBeGreaterThan(1000);
  });

  it('opens in the device language and keeps a saved choice over it', async () => {
    for (const [languages, expected] of [
      [['ar-EG', 'en-US'], 'ar'],
      [['en-US', 'ar-EG'], 'en'],
      [['fr-FR'], 'en'],
    ] as const) {
      const opened = await device([...languages]);
      expect(opened.currentInterfaceLanguage()).toBe(expected);
      expect(opened.page.documentElement).toEqual({
        lang: expected,
        dir: expected === 'ar' ? 'rtl' : 'ltr',
      });
    }
    const english = await device(['ar-EG'], 'theme=dark; nod.language=en');
    expect(english.currentInterfaceLanguage()).toBe('en');
    const arabic = await device(['en-US'], 'nod.language=ar');
    expect(arabic.currentInterfaceLanguage()).toBe('ar');
  });

  it('changes at once, is saved, and leaves the chat language alone', async () => {
    const opened = await device(['en-US']);
    await opened.setInterfaceChoice('ar');
    expect(opened.page.cookie).toContain('nod.language=ar');
    expect(opened.uiText('common.try')).toBe(interfaceAr['common.try']);
    expect(opened.currentChatLanguage()).toBe('en');
    opened.setChatLanguage('ar');
    await opened.setInterfaceChoice('en');
    expect(opened.currentChatLanguage()).toBe('ar');
    expect(opened.uiText('common.try')).toBe(interfaceEn['common.try']);
  });
});
