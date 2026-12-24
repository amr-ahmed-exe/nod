import { uiText } from './chat-language';

export const settingsSections = [
  { id: 'general', label: 'General', title: () => uiText('section.general'), path: '/settings' },
  {
    id: 'notifications',
    label: 'Notifications',
    title: () => uiText('section.notifications'),
    path: '/settings/notifications',
  },
  {
    id: 'models',
    label: 'Models',
    title: () => uiText('section.models'),
    path: '/settings/models',
  },
  {
    id: 'voice',
    label: 'Voice & audio',
    title: () => uiText('section.voice'),
    path: '/settings/voice',
  },
  {
    id: 'memory',
    label: 'Memory',
    title: () => uiText('section.memory'),
    path: '/settings/memory',
  },
  {
    id: 'skills',
    label: 'Skills',
    title: () => uiText('section.skills'),
    path: '/settings/skills',
  },
  {
    id: 'computer',
    label: 'Computer use',
    title: () => uiText('section.computer'),
    path: '/settings/computer-use',
  },
  {
    id: 'devices',
    label: 'Devices',
    title: () => uiText('section.devices'),
    path: '/settings/devices',
  },
  {
    id: 'privacy',
    label: 'Privacy & data',
    title: () => uiText('section.privacy'),
    path: '/settings/privacy',
  },
  { id: 'usage', label: 'Usage', title: () => uiText('section.usage'), path: '/usage' },
  { id: 'vault', label: 'Vault', title: () => uiText('section.vault'), path: '/vault' },
] as const;

export const settingsListPath = '/settings';
const phoneGeneralPath = '/settings/general';

export function isSettingsPage(path: string) {
  return path === phoneGeneralPath || settingsSections.some((section) => section.path === path);
}

export function phoneSettingsPath(section: (typeof settingsSections)[number]) {
  return section.id === 'general' ? phoneGeneralPath : section.path;
}
