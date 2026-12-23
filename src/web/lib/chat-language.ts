import { useSyncExternalStore } from 'react';

export type ChatLanguage = 'en' | 'ar';
export type InterfaceChoice = 'system' | ChatLanguage;
type Plural = Partial<Record<Intl.LDMLPluralRule, string>> & { other: string };
type Entry = string | string[] | Plural;
type Table = Record<string, Entry>;
type Values = Record<string, string | number>;

const tables: Record<ChatLanguage, Table> = { en: {}, ar: {} };
const interfaceTables: Partial<Record<ChatLanguage, Table>> = {};
const listeners = new Set<() => void>();
let current: ChatLanguage = 'en';
let loaded = false;

function announce() {
  for (const listener of listeners) listener();
}

export function subscribeLanguage(listener: () => void) {
  listeners.add(listener);
  return () => {
    listeners.delete(listener);
  };
}

export const chatLanguageReady = Promise.all([
  import('../locale/en.json'),
  import('../locale/ar.json'),
]).then(([en, ar]) => {
  tables.en = en.default as Table;
  tables.ar = ar.default as Table;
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
    subscribeLanguage,
    () => `${current}:${loaded}`,
    () => 'en:false',
  );
  return current;
}

const choiceCookie = 'nod.language';

function savedChoice(): InterfaceChoice {
  try {
    const value = document.cookie
      .split('; ')
      .find((entry) => entry.startsWith(`${choiceCookie}=`))
      ?.slice(choiceCookie.length + 1);
    return value === 'ar' || value === 'en' ? value : 'system';
  } catch {
    return 'system';
  }
}

function resolveLanguage(choice: InterfaceChoice): ChatLanguage {
  if (choice !== 'system') return choice;
  if (typeof navigator === 'undefined') return 'en';
  const device = navigator.languages?.[0] ?? navigator.language;
  return /^ar\b/i.test(device ?? '') ? 'ar' : 'en';
}

let choice = savedChoice();
let shown = resolveLanguage(choice);

async function loadInterface(language: ChatLanguage) {
  interfaceTables[language] ??= (
    language === 'ar'
      ? await import('../locale/interface/ar.json')
      : await import('../locale/interface/en.json')
  ).default as Table;
}

function show(language: ChatLanguage) {
  shown = language;
  if (typeof document !== 'undefined' && document.documentElement) {
    document.documentElement.lang = language;
    document.documentElement.dir = language === 'ar' ? 'rtl' : 'ltr';
  }
  announce();
}

async function showResolved() {
  const language = resolveLanguage(choice);
  await loadInterface(language);
  if (language === resolveLanguage(choice)) show(language);
}

export const interfaceReady = showResolved().catch(async () => {
  await loadInterface('en');
  show('en');
});

if (typeof window !== 'undefined')
  window.addEventListener?.('languagechange', () => void showResolved().catch(() => {}));

export const currentInterfaceLanguage = () => shown;
export const interfaceChoice = () => choice;

export function setInterfaceChoice(next: InterfaceChoice) {
  const age = next === 'system' ? 0 : 34_560_000;
  document.cookie = `${choiceCookie}=${next}; path=/; max-age=${age}; samesite=strict`;
  choice = next;
  return showResolved();
}

export function useInterfaceLanguage(): ChatLanguage {
  return useSyncExternalStore(
    subscribeLanguage,
    () => (interfaceTables[shown] ? shown : 'en'),
    () => 'en',
  );
}

export function useInterfaceChoice(): InterfaceChoice {
  return useSyncExternalStore(subscribeLanguage, interfaceChoice, () => 'system');
}

function fill(entry: Entry | undefined, language: ChatLanguage, values: Values): string {
  const form =
    entry && typeof entry === 'object' && !Array.isArray(entry)
      ? (entry[new Intl.PluralRules(language).select(Number(values.count))] ?? entry.other)
      : entry;
  const template = typeof form === 'string' ? form : '';
  return template.replace(/\{(\w+)\}/g, (match, name: string) =>
    name in values ? String(values[name]) : match,
  );
}

export function chatText(language: ChatLanguage, key: string, values: Values = {}): string {
  return fill(tables[language][key] ?? tables.en[key], language, values);
}

export function uiText(key: string, values: Values = {}): string {
  return fill(interfaceTables[shown]?.[key], shown, values);
}

export function chatList(language: ChatLanguage, key: string): string[] {
  const entry = tables[language][key] ?? tables.en[key];
  return Array.isArray(entry) ? entry : [];
}
