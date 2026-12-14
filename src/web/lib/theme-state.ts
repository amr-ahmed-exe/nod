import {
  normalizeThemeName,
  normalizeThemePreference,
  type AccountTheme,
  type ThemeName,
} from '../../shared/account';
import {
  desktopPreferences,
  desktopSettingsAvailable,
  desktopWindowControlsAvailable,
  setDesktopTheme,
  subscribeDesktopPreferences,
  type DesktopPreferences,
} from './desktop';
import type { analyticsForCurrentSession } from './analytics';

type Theme = ThemeName;
type ThemePreference = AccountTheme;

const storageKey = 'nod.theme';
const changeEvent = 'nod:theme';
let chosenTheme: Theme | undefined;
let accountTheme: ThemePreference | undefined;
let desktopTheme: Theme | undefined;
let desktopPreference: ThemePreference | undefined;
let desktopPreferencesReady: Promise<DesktopPreferences | undefined> | undefined;

function resolvedTheme(): Theme {
  const preference = desktopSettingsAvailable()
    ? (desktopTheme ?? chosenTheme)
    : (accountTheme ?? chosenTheme);
  const explicit = normalizeThemeName(preference);
  return (
    explicit ?? (window.matchMedia?.('(prefers-color-scheme: dark)').matches ? 'dark' : 'light')
  );
}

function savedTheme(): Theme | undefined {
  try {
    const raw = window.localStorage.getItem(storageKey);
    const normalized = normalizeThemeName(raw);
    if (raw === 'catppuccin-mocha' && normalized)
      window.localStorage.setItem(storageKey, normalized);
    return normalized;
  } catch {
    return undefined;
  }
}

export function currentTheme(): Theme {
  return normalizeThemeName(document.documentElement.dataset.theme) ?? 'light';
}

export function isDarkTheme(theme: Theme = currentTheme()): boolean {
  return theme !== 'light';
}

function applyTheme(theme: Theme) {
  document.documentElement.dataset.theme = theme;
  document.documentElement.style.colorScheme = theme === 'light' ? 'light' : 'dark';
  document
    .querySelector('meta[name="theme-color"]')
    ?.setAttribute('content', window.getComputedStyle(document.documentElement).backgroundColor);
  window.dispatchEvent(new Event(changeEvent));
}

function applyDesktopPreferences(preferences: DesktopPreferences) {
  const normalizedPref = normalizeThemePreference(preferences.theme) ?? 'system';
  const normalizedResolved = normalizeThemeName(preferences.resolvedTheme);
  desktopPreference = normalizedPref;
  desktopTheme = normalizedResolved;
  chosenTheme = normalizedPref === 'system' ? undefined : normalizedPref;
  try {
    window.localStorage.setItem(storageKey, normalizedPref);
  } catch {}
  applyTheme(resolvedTheme());
}

export async function changeTheme(
  theme: ThemePreference,
  capture: ReturnType<typeof analyticsForCurrentSession>,
) {
  const normalized = normalizeThemePreference(theme) ?? 'system';
  if (desktopSettingsAvailable()) {
    let previous = desktopPreference;
    if (previous === undefined) {
      const initial = await (desktopPreferencesReady ??
        desktopPreferences()?.catch(() => undefined));
      previous = desktopPreference ?? normalizeThemePreference(initial?.theme);
    }
    const preferences = await setDesktopTheme(normalized);
    if (preferences) {
      applyDesktopPreferences(preferences);
      if (previous !== undefined && previous !== normalized && preferences.theme === normalized)
        capture('local_setting_changed', { setting: 'theme', value: normalized });
    }
    return;
  }
  chosenTheme = normalized === 'system' ? undefined : normalized;
  try {
    const previous = window.localStorage.getItem(storageKey);
    window.localStorage.setItem(storageKey, normalized);
    if (previous !== normalized && window.localStorage.getItem(storageKey) === normalized)
      capture('local_setting_changed', { setting: 'theme', value: normalized });
  } catch {}
  applyTheme(resolvedTheme());
}

export function applyAccountTheme(theme?: ThemePreference) {
  accountTheme = theme === undefined ? undefined : (normalizeThemePreference(theme) ?? 'system');
  applyTheme(resolvedTheme());
}

export function subscribeTheme(listener: () => void) {
  window.addEventListener(changeEvent, listener);
  return () => window.removeEventListener(changeEvent, listener);
}

export function initializeTheme() {
  const system = window.matchMedia?.('(prefers-color-scheme: dark)');
  accountTheme = undefined;
  desktopTheme = undefined;
  desktopPreference = undefined;
  if (desktopSettingsAvailable()) document.documentElement.dataset.desktop = 'true';
  if (desktopWindowControlsAvailable()) document.documentElement.dataset.windowControls = 'true';
  const update = () => applyTheme(resolvedTheme());
  chosenTheme = savedTheme();
  update();
  let active = true;
  let revision = 0;
  const unsubscribe = subscribeDesktopPreferences((preferences) => {
    revision++;
    if (active) applyDesktopPreferences(preferences);
  });
  desktopPreferencesReady = desktopPreferences()?.catch(() => undefined);
  void desktopPreferencesReady
    ?.then((preferences) => {
      if (preferences && active && revision === 0) applyDesktopPreferences(preferences);
    })
    .catch(() => {});
  const storage = (event: StorageEvent) => {
    if (event.key !== storageKey && event.key !== null) return;
    if (desktopSettingsAvailable()) return;
    chosenTheme = savedTheme();
    update();
  };
  system?.addEventListener('change', update);
  window.addEventListener('storage', storage);
  return () => {
    active = false;
    unsubscribe();
    system?.removeEventListener('change', update);
    window.removeEventListener('storage', storage);
  };
}
