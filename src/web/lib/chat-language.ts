import { useSyncExternalStore } from 'react';
import ar from '../locale/ar.json';
import en from '../locale/en.json';

export type ChatLanguage = 'en' | 'ar';
type Entry = string | string[];

const tables: Record<ChatLanguage, Record<string, Entry>> = { en, ar };
const listeners = new Set<() => void>();
let current: ChatLanguage = 'en';

export function setChatLanguage(next: unknown) {
  const language: ChatLanguage = next === 'ar' ? 'ar' : 'en';
  if (language === current) return;
  current = language;
  for (const listener of listeners) listener();
}

export function useChatLanguage(): ChatLanguage {
  return useSyncExternalStore(
    (listener) => {
      listeners.add(listener);
      return () => listeners.delete(listener);
    },
    () => current,
    () => 'en',
  );
}

export function chatText(
  language: ChatLanguage,
  key: string,
  values: Record<string, string | number> = {},
): string {
  const entry = tables[language][key] ?? tables.en[key];
  const template = typeof entry === 'string' ? entry : key;
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in values ? String(values[name]) : match,
  );
}

export function chatList(language: ChatLanguage, key: string): string[] {
  const entry = tables[language][key] ?? tables.en[key];
  return Array.isArray(entry) ? entry : [];
}
