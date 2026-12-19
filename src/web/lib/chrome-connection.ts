export type ChromeStatus = {
  available: boolean;
  enabled: boolean;
  running: boolean;
  browsers: string[];
  registered: string[];
  connected: boolean;
  disconnectedByOwner: boolean;
  extensionSeen: boolean;
  extensionVersion: string | null;
  profileName: string | null;
  activeHost: string | null;
  extensionFolder: string | null;
  error: string | null;
};

export type ChromeConnection =
  'error' | 'no-browser' | 'connected' | 'disconnected' | 'not-connecting' | 'waiting';

export function connectionState(data: ChromeStatus): ChromeConnection {
  if (data.error) return 'error';
  if (data.browsers.length === 0) return 'no-browser';
  if (data.connected) return 'connected';
  if (data.disconnectedByOwner) return 'disconnected';
  if (data.extensionSeen) return 'not-connecting';
  return 'waiting';
}

export function checkedBrowsers(data: ChromeStatus): string[] {
  return data.registered.length > 0 ? data.registered : data.browsers;
}

export function listNames(names: string[]): string {
  if (names.length <= 1) return names[0] ?? '';
  return `${names.slice(0, -1).join(', ')} and ${names[names.length - 1]}`;
}
