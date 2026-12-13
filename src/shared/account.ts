import type { Preferences } from './contracts';
import type { AnalyticsConfiguration } from './analytics';
import themesConfig from './themes.json';

export type ThemeName = 'light' | 'dark' | 'amoled' | 'semi-amoled' | 'cmlk';
export type AccountTheme = 'system' | ThemeName;

const themeIds = new Set<string>(themesConfig.themes.map(({ id }) => id));
const legacyThemes: Record<string, string> = themesConfig.legacy;

export const themeIdsList: readonly ThemeName[] = themesConfig.themes.map(
  ({ id }) => id as ThemeName,
);

export const themeLabels = Object.fromEntries([
  ['system', 'System'],
  ...themesConfig.themes.map(({ id, label }) => [id, label]),
]) as Record<AccountTheme, string>;

export const accountThemes: readonly AccountTheme[] = ['system', ...themeIdsList];

export function normalizeThemeName(value: unknown): ThemeName | undefined {
  if (typeof value !== 'string') return undefined;
  const trimmed = value.trim();
  const canonical = legacyThemes[trimmed] ?? trimmed;
  return themeIds.has(canonical) ? (canonical as ThemeName) : undefined;
}

export function normalizeThemePreference(value: unknown): AccountTheme | undefined {
  if (typeof value !== 'string') return undefined;
  if (value.trim() === 'system') return 'system';
  return normalizeThemeName(value);
}

export interface AccountUser {
  id: string;
  name: string;
  email: string | null;
  avatarUrl: string | null;
}

export interface AccountSettings {
  theme: AccountTheme;
  onboardingCompleted: boolean;
  usageData: boolean;
  traces: boolean;
  teamBotsNotified: boolean;
  teamBotsDismissed: boolean;
  botsIntroSeen: boolean;
}

export interface SessionResponse {
  analytics?: AnalyticsConfiguration;
  user: AccountUser | null;
  settings: (AccountSettings & { usageDataRevision?: string }) | null;
  capabilities: {
    developer: boolean;
    turnTraces?: boolean;
    traces: boolean;
    updatesEmail: boolean;
  };
}

export interface AccountUpdate {
  theme?: AccountTheme;
  onboardingCompleted?: true;
  usageData?: boolean;
  traces?: boolean;
  teamBotsNotified?: true;
  teamBotsDismissed?: true;
  botsIntroSeen?: true;
}

export type AccountPreferences = Preferences;
