import { useSyncExternalStore } from 'react';

export type ChatLanguage = 'en' | 'ar';
type Plural = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string };
type Entry = string | string[] | Plural;

const tables: Record<ChatLanguage, Record<string, Entry>> = { en: {}, ar: {} };
const listeners = new Set<() => void>();
let current: ChatLanguage = 'en';
let loaded = false;

function announce() {
  for (const listener of listeners) listener();
}

export const chatLanguageReady = Promise.all([
  import('../locale/en.json'),
  import('../locale/ar.json'),
]).then(([en, ar]) => {
  tables.en = en.default as Record<string, Entry>;
  tables.ar = ar.default as Record<string, Entry>;
  loaded = true;
  announce();
});

export const currentChatLanguage = () => current;

export function setChatLanguage(next: unknown) {
  const language: ChatLanguage = next === 'ar' ? 'ar' : 'en';
  if (language === current) return;
  current = language;
  announce();
}

export function useChatLanguage(): ChatLanguage {
  useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => `${current}:${loaded}`,
    () => 'en:false',
  );
  return current;
}

export function chatText(
  language: ChatLanguage,
  key: string,
  values: Record<string, string | number> = {},
): string {
  const entry = tables[language][key] ?? tables.en[key];
  const form =
    entry && typeof entry === 'object' && !Array.isArray(entry)
      ? (entry[new Intl.PluralRules(language).select(Number(values.count))] ?? entry.other)
      : entry;
  const template = typeof form === 'string' ? form : '';
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in values ? String(values[name]) : match,
  );
}

export function chatList(language: ChatLanguage, key: string): string[] {
  const entry = tables[language][key] ?? tables.en[key];
  return Array.isArray(entry) ? entry : [];
}
